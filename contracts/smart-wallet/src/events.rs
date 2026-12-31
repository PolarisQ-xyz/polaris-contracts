//! `#[contractevent]` definitions; layout matches the former bare publish.
use soroban_sdk::{contractevent, Bytes, BytesN};

#[contractevent(topics = ["init"], data_format = "vec")]
pub struct Init {
    pub origin: Bytes,
    pub public_key: BytesN<65>,
}
