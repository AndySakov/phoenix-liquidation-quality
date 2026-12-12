//! Read-only Solana JSON-RPC with a disk cache for transactions. Nothing here signs or sends.

use std::{
    fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::tx::RawTx;

pub const PUBLIC_RPC: &str = "https://api.mainnet-beta.solana.com";

pub struct Rpc {
    url: String,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureInfo {
    pub signature: String,
    pub block_time: Option<i64>,
    pub err: Option<Value>,
}

impl Rpc {
    /// `RPC` env var if set and not blank, else the public mainnet endpoint.
    pub fn from_env() -> Self {
        Self {
            url: endpoint(std::env::var("RPC").ok()),
            http: reqwest::blocking::Client::new(),
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut last = String::new();
        for attempt in 1..=8u64 {
            match self.http.post(&self.url).json(&body).send() {
                Ok(resp) if resp.status().as_u16() == 429 => last = "HTTP 429".into(),
                Ok(resp) => match resp.json::<Value>() {
                    Ok(mut v) => match v.get("error") {
                        Some(e) => last = e.to_string(),
                        None => return Ok(v["result"].take()),
                    },
                    Err(e) => last = format!("response is not JSON: {}", e.without_url()),
                },
                Err(e) => last = e.without_url().to_string(),
            }
            eprintln!("rpc {method} attempt {attempt}: {last}");
            sleep(Duration::from_millis(1500 * attempt));
        }
        bail!("rpc {method} failed: {last}")
    }

    /// One page (up to 1,000) of signatures for `address`, newest first, older than `before`.
    pub fn signatures(&self, address: &str, before: Option<&str>) -> Result<Vec<SignatureInfo>> {
        let mut opts = json!({"limit": 1000});
        if let Some(b) = before {
            opts["before"] = json!(b);
        }
        let v = self.call("getSignaturesForAddress", json!([address, opts]))?;
        serde_json::from_value(v).context("getSignaturesForAddress result")
    }

    pub fn transaction_json(&self, sig: &str) -> Result<Value> {
        let v = self.call(
            "getTransaction",
            json!([sig, {"maxSupportedTransactionVersion": 1, "encoding": "json"}]),
        )?;
        if v.is_null() {
            bail!("transaction {sig} not found");
        }
        Ok(v)
    }
}

/// A blank value, such as an unset CI secret, means the public endpoint.
fn endpoint(var: Option<String>) -> String {
    var.map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| PUBLIC_RPC.to_string())
}

/// Raw `getTransaction` results stored as `<dir>/<sig>.json`. A cached transaction is never
/// fetched again.
pub struct TxCache {
    dir: PathBuf,
}

impl TxCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, sig: &str) -> PathBuf {
        self.dir.join(format!("{sig}.json"))
    }

    pub fn get(&self, sig: &str) -> Result<Option<RawTx>> {
        read_tx(&self.path(sig))
    }

    /// Cached transaction, or fetch it with `rpc`, store it and return it.
    pub fn get_or_fetch(&self, rpc: &Rpc, sig: &str) -> Result<RawTx> {
        if let Some(tx) = self.get(sig)? {
            return Ok(tx);
        }
        let v = rpc.transaction_json(sig)?;
        fs::create_dir_all(&self.dir)?;
        fs::write(self.path(sig), serde_json::to_vec(&v)?)?;
        serde_json::from_value(v).with_context(|| format!("parse transaction {sig}"))
    }
}

fn read_tx(path: &Path) -> Result<Option<RawTx>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(
            serde_json::from_slice(&b).with_context(|| format!("parse {}", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_rpc_variable_means_public_mainnet() {
        assert_eq!(endpoint(None), "https://api.mainnet-beta.solana.com");
        assert_eq!(
            endpoint(Some(" ".into())),
            "https://api.mainnet-beta.solana.com"
        );
        assert_eq!(
            endpoint(Some("https://rpc.example/x ".into())),
            "https://rpc.example/x"
        );
    }
}
