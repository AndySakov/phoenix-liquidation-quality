//! Phoenix self-CPI events from a transaction, and the liquidation fills among them.

use anyhow::{Context, Result, anyhow, bail};
use phoenix_rise_events::{
    MarketEvent, PhoenixLogInstruction,
    market_events::{MarketEventHeader, OrderPacketKind, Side as BookSide},
    parse,
};
use serde::{Deserialize, Serialize};

use crate::tx::RawTx;

pub const PHOENIX_PROGRAM: &str = "EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih";

/// Direction of the forced order: `Sell` closes a long, `Buy` closes a short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Market {
    pub symbol: String,
    pub asset_id: u32,
    pub tick_size: u32,
    pub base_lot_decimals: i8,
    pub quote_lot_decimals: u8,
}

/// Best bid and ask in ticks from the market's price update emitted with the fill, i.e. the
/// book the fill left behind.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BookAfter {
    pub best_bid_ticks: Option<u64>,
    pub best_ask_ticks: Option<u64>,
}

/// Phoenix's own mark and spot (oracle) price in ticks from the market summary emitted with
/// the fill. Phoenix does not emit one in every liquidation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Summary {
    pub mark_ticks: u64,
    pub spot_ticks: u64,
}

/// One `LiquidationWithFee` event with its market and the side of the forced order.
/// Quantities are raw on-chain units: ticks, base lots and quote lots.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Liquidation {
    pub sig: String,
    pub slot: u64,
    pub block_time: i64,
    pub market: Market,
    pub side: Side,
    /// IOC limit price of the forced order, if it carried one.
    pub limit_ticks: Option<u64>,
    pub liquidated_trader: String,
    pub liquidator: String,
    pub liquidation_size: u64,
    pub mark_ticks: u64,
    pub base_lots_filled: u64,
    pub quote_lots_filled: u64,
    /// Matched quote lots before the taker fee.
    pub filled_notional: u64,
    pub position_closed: bool,
    pub liquidation_fee_bps: u16,
    pub fee_charged: u64,
    pub book_after: Option<BookAfter>,
    pub summary: Option<Summary>,
}

/// All Phoenix market events emitted through self-CPI in `tx`, in order.
pub fn events(tx: &RawTx) -> Result<Vec<MarketEvent>> {
    let keys: Vec<&str> = tx.account_keys().collect();
    let mut datas = Vec::new();
    for group in &tx.meta.inner_instructions {
        for ix in &group.instructions {
            let program = keys
                .get(ix.program_id_index)
                .ok_or_else(|| anyhow!("programIdIndex {} out of range", ix.program_id_index))?;
            if *program == PHOENIX_PROGRAM {
                let data = bs58::decode(&ix.data)
                    .into_vec()
                    .context("inner instruction data is not base58")?;
                datas.push(data);
            }
        }
    }
    Ok(parse(datas.iter().filter_map(|d| {
        PhoenixLogInstruction::from_instruction_data(d)
    })))
}

/// Every liquidation fill in `tx`. Empty when the transaction holds none.
pub fn liquidations(sig: &str, tx: &RawTx) -> Result<Vec<Liquidation>> {
    if tx.meta.err.is_some() {
        return Ok(Vec::new());
    }
    let evs = events(tx)?;
    let mut out = Vec::new();
    let mut header: Option<&MarketEventHeader> = None;
    let mut order: Option<(usize, Side, Option<u64>)> = None;
    for (i, ev) in evs.iter().enumerate() {
        match ev {
            MarketEvent::Header(h) => {
                header = Some(h);
                order = None;
            }
            MarketEvent::OrderPacket(op) => {
                let (side, limit) = order_side(&op.order_packet.kind);
                order = Some((i, side, limit));
            }
            MarketEvent::LiquidationWithFee(l) => {
                let h = header.ok_or_else(|| anyhow!("{sig}: liquidation before any header"))?;
                if h.asset_id != l.asset_id {
                    bail!(
                        "{sig}: liquidation asset {} under header asset {}",
                        l.asset_id,
                        h.asset_id
                    );
                }
                let (order_at, side, limit_ticks) =
                    order.ok_or_else(|| anyhow!("{sig}: liquidation without an order packet"))?;
                let block_time = tx
                    .block_time
                    .ok_or_else(|| anyhow!("{sig}: transaction has no blockTime"))?;
                // Phoenix emits the fill's events between its order packet and the
                // LiquidationWithFee: OrderPacket, fills, PricesUpdated, [MarketSummary].
                let fill_events = &evs[order_at + 1..i];
                let book_after = fill_events.iter().rev().find_map(|e| match e {
                    MarketEvent::PricesUpdated(p) if p.asset_id == l.asset_id => Some(BookAfter {
                        best_bid_ticks: p.new_best_bid.map(|t| t.as_inner()),
                        best_ask_ticks: p.new_best_ask.map(|t| t.as_inner()),
                    }),
                    _ => None,
                });
                let summary = fill_events.iter().rev().find_map(|e| match e {
                    MarketEvent::MarketSummary(m) if m.asset_id == l.asset_id => Some(Summary {
                        mark_ticks: m.mark_price.as_inner(),
                        spot_ticks: m.spot_price.as_inner(),
                    }),
                    _ => None,
                });
                out.push(Liquidation {
                    sig: sig.to_string(),
                    slot: tx.slot,
                    block_time,
                    market: Market {
                        symbol: h.asset_symbol.to_string(),
                        asset_id: h.asset_id,
                        tick_size: h.tick_size,
                        base_lot_decimals: h.base_lot_decimals,
                        quote_lot_decimals: h.quote_lot_decimals,
                    },
                    side,
                    limit_ticks,
                    liquidated_trader: bs58::encode(l.liquidated_trader).into_string(),
                    liquidator: bs58::encode(l.liquidator).into_string(),
                    liquidation_size: l.liquidation_size.as_inner(),
                    mark_ticks: l.mark_price.as_inner(),
                    base_lots_filled: l.base_lots_filled.as_inner(),
                    quote_lots_filled: l.quote_lots_filled.as_inner(),
                    filled_notional: l.filled_notional.as_inner(),
                    position_closed: l.position_closed,
                    liquidation_fee_bps: l.liquidation_fee_bps,
                    fee_charged: l.fee_charged.as_inner(),
                    book_after,
                    summary,
                });
            }
            _ => {}
        }
    }
    Ok(out)
}

fn order_side(kind: &OrderPacketKind) -> (Side, Option<u64>) {
    let (side, limit) = match kind {
        OrderPacketKind::ImmediateOrCancel {
            side,
            price_in_ticks,
            ..
        } => (side, price_in_ticks.map(|t| t.as_inner())),
        OrderPacketKind::Limit {
            side,
            price_in_ticks,
            ..
        }
        | OrderPacketKind::PostOnly {
            side,
            price_in_ticks,
            ..
        } => (side, Some(price_in_ticks.as_inner())),
    };
    let side = match side {
        BookSide::Bid => Side::Buy,
        BookSide::Ask => Side::Sell,
    };
    (side, limit)
}
