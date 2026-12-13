//! Phoenix liquidation quality: decode Phoenix perps liquidations and score each fill
//! against Phoenix mark and CoinGecko reference prices.

pub mod coingecko;
pub mod decode;
pub mod monitor;
pub mod reference;
pub mod report;
pub mod rpc;
pub mod score;
pub mod site;
pub mod tx;
