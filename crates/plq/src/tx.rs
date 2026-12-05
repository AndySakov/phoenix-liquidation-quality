//! The subset of a `getTransaction` (encoding `json`) result the decoder reads.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawTx {
    pub slot: u64,
    pub block_time: Option<i64>,
    pub transaction: Transaction,
    pub meta: Meta,
}

#[derive(Debug, Deserialize)]
pub struct Transaction {
    pub message: Message,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub account_keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub err: Option<serde_json::Value>,
    #[serde(default)]
    pub inner_instructions: Vec<InnerInstructions>,
    #[serde(default)]
    pub loaded_addresses: LoadedAddresses,
    #[serde(default)]
    pub log_messages: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct LoadedAddresses {
    #[serde(default)]
    pub writable: Vec<String>,
    #[serde(default)]
    pub readonly: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct InnerInstructions {
    pub instructions: Vec<CompiledInstruction>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledInstruction {
    pub program_id_index: usize,
    pub data: String,
}

impl RawTx {
    /// Static account keys followed by lookup-table writable then readonly keys, the order
    /// `programIdIndex` refers to.
    pub fn account_keys(&self) -> impl Iterator<Item = &str> {
        let m = &self.meta.loaded_addresses;
        self.transaction
            .message
            .account_keys
            .iter()
            .chain(&m.writable)
            .chain(&m.readonly)
            .map(String::as_str)
    }
}
