//! Phoenix's mark and oracle spot for every market, from its perp asset map account.

use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use phoenix_rise_accounts::perp_asset_map::PerpAssetMap;
use serde::{Deserialize, Serialize};

use crate::rpc::Rpc;

/// Phoenix's perp asset map: one 1.6 MB account holding every market's metadata and prices.
pub const PERP_ASSET_MAP: &str = "2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC";

/// Every Phoenix perp market is quoted in a 6-decimal dollar token, one quote lot per unit.
const QUOTE_LOT_DECIMALS: i32 = 6;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainMark {
    pub symbol: String,
    /// Mark price in dollars.
    pub mark: f64,
    /// The slot Phoenix set the mark at.
    pub mark_slot: u64,
    /// Median of Phoenix's fresh exchange spot prices (its oracle), in dollars; `None` when it
    /// holds none.
    pub spot: Option<f64>,
}

/// Every active perp market's mark in the perp asset map's raw bytes.
pub fn marks(perp_asset_map: &[u8]) -> Result<Vec<ChainMark>> {
    let map = PerpAssetMap::try_from_account_bytes(perp_asset_map)
        .map_err(|e| anyhow!("perp asset map: {e:?}"))?;
    let mut out = Vec::new();
    for entry in map.iter() {
        let entry = entry.map_err(|e| anyhow!("perp asset map entry: {e:?}"))?;
        let params = entry.metadata.static_market_params();
        let px_per_tick = params.tick_size.as_inner() as f64
            * 10f64.powi(i32::from(params.base_lot_decimals) - QUOTE_LOT_DECIMALS);
        let mark = entry.metadata.oracle_price().mark_price;
        let mut spots: Vec<u64> = mark
            .spot_price_component
            .last_exchange_spot_price
            .iter()
            .map(|p| p.ticks.as_inner())
            .filter(|&t| t > 0)
            .collect();
        spots.sort_unstable();
        let spot = match spots.len() {
            0 => None,
            n if n % 2 == 1 => Some(spots[n / 2] as f64),
            n => Some((spots[n / 2 - 1] as f64 + spots[n / 2] as f64) / 2.0),
        };
        let ticks = mark.price.ticks.as_inner();
        if ticks == 0 {
            continue;
        }
        out.push(ChainMark {
            symbol: entry.symbol.as_str().to_string(),
            mark: ticks as f64 * px_per_tick,
            mark_slot: mark.price.slot,
            spot: spot.map(|s| s * px_per_tick),
        });
    }
    Ok(out)
}

/// Decode a `base64+zstd` account data string.
pub fn unpack(data: &str) -> Result<Vec<u8>> {
    let packed = base64::engine::general_purpose::STANDARD
        .decode(data)
        .context("account data is not base64")?;
    zstd::decode_all(packed.as_slice()).context("account data is not zstd")
}

/// The slot read at, and every market's mark. The account compresses to a few tens of KB.
pub fn fetch(rpc: &Rpc) -> Result<(u64, Vec<ChainMark>)> {
    let v = rpc.account_info(PERP_ASSET_MAP, "base64+zstd")?;
    let slot = v["context"]["slot"].as_u64().unwrap_or(0);
    let data = v["value"]["data"][0]
        .as_str()
        .ok_or_else(|| anyhow!("getAccountInfo returned no data for the perp asset map"))?;
    Ok((slot, marks(&unpack(data)?)?))
}
