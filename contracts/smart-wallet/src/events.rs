//! `#[contractevent]` definitions; layout matches the former bare publish.
use soroban_sdk::{contractevent, Bytes};

#[contractevent(topics = ["init"], data_format = "single-value")]
pub struct Init {
    pub origin: Bytes,
}
