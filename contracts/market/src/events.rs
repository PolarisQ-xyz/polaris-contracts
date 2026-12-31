//! Typed `#[contractevent]` definitions for the market contract.
//!
//! Each struct reproduces the topic/data layout of the former bare
//! `env.events().publish((symbol_short!(..), ..), ..)` call: the explicit
//! `topics = [..]` prefix keeps the original topic symbol, `#[topic]` fields
//! follow it, and `data_format = "vec"` / `"single-value"` keep data as a
//! positional tuple / bare value rather than the macro's default map.

use soroban_sdk::{contractevent, Address};

use crate::{MarketStatus, Prediction, SettlementSource};

#[contractevent(topics = ["paused"], data_format = "single-value")]
pub struct Paused {}

#[contractevent(topics = ["unpaused"], data_format = "single-value")]
pub struct Unpaused {}

#[contractevent(topics = ["propose"], data_format = "vec")]
pub struct Propose {
    #[topic]
    pub current_admin: Address,
    pub proposed: Address,
    pub expires_at: u64,
}

#[contractevent(topics = ["prop_canc"], data_format = "single-value")]
pub struct ProposalCancelled {
    #[topic]
    pub current_admin: Address,
    pub proposed: Address,
}

#[contractevent(topics = ["newadmin"], data_format = "single-value")]
pub struct NewAdmin {
    pub new_admin: Address,
}

#[contractevent(topics = ["split"], data_format = "vec")]
pub struct Split {
    #[topic]
    pub user: Address,
    pub amount: i128,
    pub total_supply: i128,
}

#[contractevent(topics = ["merge"], data_format = "vec")]
pub struct Merge {
    #[topic]
    pub user: Address,
    pub amount: i128,
    pub total_supply: i128,
}

#[contractevent(topics = ["buy"], data_format = "vec")]
pub struct Buy {
    #[topic]
    pub user: Address,
    #[topic]
    pub prediction: Prediction,
    pub collateral_amount: i128,
    pub amount_out: i128,
    pub fee_bps: u32,
    pub pool_yes: i128,
    pub pool_no: i128,
    pub total_supply: i128,
}

#[contractevent(topics = ["sell"], data_format = "vec")]
pub struct Sell {
    #[topic]
    pub user: Address,
    #[topic]
    pub prediction: Prediction,
    pub shares_in: i128,
    pub collateral_out: i128,
    pub fee_bps: u32,
    pub pool_yes: i128,
    pub pool_no: i128,
    pub total_supply: i128,
}

#[contractevent(topics = ["xfer"], data_format = "single-value")]
pub struct Xfer {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    #[topic]
    pub prediction: Prediction,
    pub amount: i128,
}

#[contractevent(topics = ["settle"], data_format = "vec")]
pub struct Settle {
    pub status: MarketStatus,
    pub final_cents: i128,
    pub source: SettlementSource,
    /// When the oracle printed the price this market settled on.
    pub price_ts: u64,
    pub treasury: Address,
    pub swept_yes: i128,
    pub swept_no: i128,
}

#[contractevent(topics = ["cancel"], data_format = "vec")]
pub struct Cancel {
    pub treasury: Address,
    pub swept_yes: i128,
    pub swept_no: i128,
}

#[contractevent(topics = ["redeem"], data_format = "vec")]
pub struct Redeem {
    #[topic]
    pub user: Address,
    pub payout: i128,
    pub by: i128,
    pub bn: i128,
    pub total_supply: i128,
}
