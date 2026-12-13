//! The monitor's HTTP API and live page.

use std::{
    convert::Infallible,
    net::SocketAddr,
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{
        Html, IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::get,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_stream::{Stream, StreamExt, wrappers::BroadcastStream};
use tower_http::cors::{AllowOrigin, CorsLayer};

use super::{
    ATTRIBUTION, Snapshot, now,
    store::{EVENTS_KEPT_S, Event, READS_KEPT_S, Read, Store},
};

const PAGE: &str = include_str!("../../assets/monitor.html");

/// The report page's origin; its preview deployments are subdomains of it.
pub const REPORT_ORIGIN: &str = "https://phoenix-liquidation-quality.pages.dev";

/// One server-sent event: `markets` (the `/api/markets` body) or `flag` (an event).
#[derive(Debug, Clone)]
pub struct Message {
    pub event: &'static str,
    pub data: Arc<String>,
}

#[derive(Clone)]
pub struct AppState {
    /// The latest `/api/markets` body, serialized once per read.
    pub snapshot: Arc<RwLock<Option<Arc<String>>>>,
    pub store: Arc<Mutex<Store>>,
    pub stream: broadcast::Sender<Message>,
}

impl AppState {
    pub fn publish(&self, snapshot: &Snapshot, events: &[Event]) -> Result<()> {
        let body = Arc::new(serde_json::to_string(snapshot)?);
        if let Ok(mut s) = self.snapshot.write() {
            *s = Some(body.clone());
        }
        for e in events {
            let _ = self.stream.send(Message {
                event: "flag",
                data: Arc::new(serde_json::to_string(e)?),
            });
        }
        let _ = self.stream.send(Message {
            event: "markets",
            data: body,
        });
        Ok(())
    }
}

/// The report page (and its previews), localhost on any port, and `null`: the report also
/// opens straight from disk, where the browser sends `Origin: null`. Every route is a public
/// read-only GET.
pub fn origin_allowed(origin: &str) -> bool {
    if origin == REPORT_ORIGIN || origin == "null" {
        return true;
    }
    if let Some(sub) = origin
        .strip_prefix("https://")
        .and_then(|h| h.strip_suffix(".phoenix-liquidation-quality.pages.dev"))
    {
        return !sub.is_empty() && sub.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    }
    ["http://localhost", "http://127.0.0.1", "http://[::1]"]
        .iter()
        .any(|host| match origin.strip_prefix(host) {
            Some("") => true,
            Some(port) => port
                .strip_prefix(':')
                .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
            None => false,
        })
}

pub fn router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &HeaderValue, _| {
            origin.to_str().is_ok_and(origin_allowed)
        }))
        .allow_methods([Method::GET]);
    Router::new()
        .route("/", get(page))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/markets", get(markets))
        .route("/api/history", get(history))
        .route("/api/events", get(events))
        .route("/api/stream", get(stream))
        .layer(cors)
        .with_state(state)
}

pub async fn serve(listen: SocketAddr, state: AppState) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(listen).await?;
    eprintln!("listening on http://{}", listener.local_addr()?);
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

async fn page() -> Html<&'static str> {
    Html(PAGE)
}

fn json_body(body: Arc<String>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.as_ref().clone(),
    )
        .into_response()
}

async fn markets(State(s): State<AppState>) -> Response {
    let snapshot = s.snapshot.read().ok().and_then(|g| g.clone());
    match snapshot {
        Some(body) => json_body(body),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "error": "no read yet: the first one lands within a minute of starting",
                "attribution": ATTRIBUTION,
            })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct HistoryQuery {
    pub market: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct History {
    pub market: String,
    pub attribution: String,
    pub points: Vec<Read>,
}

fn store_error(e: impl std::fmt::Display) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response()
}

async fn history(State(s): State<AppState>, Query(q): Query<HistoryQuery>) -> Response {
    if q.market.is_empty() || q.market.len() > 32 {
        return (StatusCode::BAD_REQUEST, "market must be a Phoenix symbol").into_response();
    }
    let points = match s.store.lock() {
        Ok(store) => store.history(&q.market, now() - READS_KEPT_S),
        Err(e) => return store_error(e),
    };
    match points {
        Ok(points) => Json(History {
            market: q.market,
            attribution: ATTRIBUTION.into(),
            points,
        })
        .into_response(),
        Err(e) => store_error(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    pub market: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Events {
    pub attribution: String,
    pub events: Vec<Event>,
}

async fn events(State(s): State<AppState>, Query(q): Query<EventsQuery>) -> Response {
    let events = match s.store.lock() {
        Ok(store) => store.events(now() - EVENTS_KEPT_S, q.market.as_deref()),
        Err(e) => return store_error(e),
    };
    match events {
        Ok(events) => Json(Events {
            attribution: ATTRIBUTION.into(),
            events,
        })
        .into_response(),
        Err(e) => store_error(e),
    }
}

async fn stream(
    State(s): State<AppState>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let first = s
        .snapshot
        .read()
        .ok()
        .and_then(|g| g.clone())
        .map(|data| Message {
            event: "markets",
            data,
        });
    let live = BroadcastStream::new(s.stream.subscribe()).filter_map(|m| m.ok());
    let all = tokio_stream::iter(first)
        .chain(live)
        .map(|m| Ok::<_, Infallible>(SseEvent::default().event(m.event).data(m.data.as_str())));
    Sse::new(all).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}
