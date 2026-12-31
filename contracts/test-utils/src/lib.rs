//! Dev-only shared test scaffolding for the Polaris contracts.
//!
//! Nothing here is production logic: it exists so `market`, `perpetual` and
//! `vault` tests stop carrying their own copies of the Lazer payload encoder,
//! the mock oracle contracts and the token-funding helper. `publish = false`
//! and an rlib-only crate type keep it out of every release wasm.

extern crate std;

use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _};
use soroban_sdk::{token, xdr, Address, Env, TryFromVal, Val, Vec};

/// The mock oracle contracts, re-exported so tests have one import path.
pub use polaris_mock_lazer as mock_lazer;
/// The one SEP-40 mock, standing in for the Reflector and RedStone legs alike
/// (both real providers implement the identical interface).
pub mod mock_sep40 {
    pub use polaris_mock_redstone::{MockRedstone as MockSep40, MockRedstoneClient as MockSep40Client};
}

/// `decimals()` reported by a mock from [`register_sep40`] until a test
/// overrides it; matches the real Reflector testnet oracle.
pub const SEP40_DECIMALS: u32 = 14;

/// The mocks refuse to run off testnet, and `Env::default()` isn't testnet.
fn use_testnet(env: &Env) {
    env.ledger().set_network_id(polaris_mock_redstone::TESTNET_NETWORK_ID);
}

/// Register a [`mock_lazer::MockLazer`], switching `env` to testnet.
pub fn register_lazer(env: &Env) -> Address {
    use_testnet(env);
    env.register(mock_lazer::MockLazer, ())
}

/// Register a [`mock_sep40::MockSep40`] reporting [`SEP40_DECIMALS`],
/// switching `env` to testnet.
pub fn register_sep40(env: &Env) -> Address {
    use_testnet(env);
    // The mock's setters are admin-only; tests drive them with mocked auth.
    env.mock_all_auths();
    let id = env.register(mock_sep40::MockSep40, (Address::generate(env),));
    mock_sep40::MockSep40Client::new(env, &id).set_decimals(&SEP40_DECIMALS);
    id
}

/// Wire-format payload matching pyth-lazer-stellar-sdk's parser: magic(4) +
/// timestamp(8, LE µs) + channel(1) + num_feeds(1) + [feed_id(4) +
/// num_props(1) + properties...]. We only encode price(0), exponent(4), and
/// feed_update_timestamp(12) — the three properties `settle` reads.
pub fn build_payload(feed_id: u32, price: i64, exponent: i16, feed_ts_micros: u64) -> std::vec::Vec<u8> {
    build_payload_with_feed_ts(feed_id, price, exponent, feed_ts_micros, Some(feed_ts_micros))
}

/// Same as `build_payload`, but lets the feed's own `feed_update_timestamp`
/// property be omitted (`None`) while the payload-level timestamp stays
/// `payload_ts_micros` — the shape that drives the
/// contracts' `unwrap_or(verified.timestamp)` fallback.
pub fn build_payload_with_feed_ts(
    feed_id: u32,
    price: i64,
    exponent: i16,
    payload_ts_micros: u64,
    feed_ts_micros: Option<u64>,
) -> std::vec::Vec<u8> {
    let mut b = std::vec::Vec::new();
    b.extend_from_slice(&2_479_346_549u32.to_le_bytes()); // magic
    b.extend_from_slice(&payload_ts_micros.to_le_bytes()); // top-level timestamp
    b.push(3); // channel = FixedRate200ms
    b.push(1); // num_feeds
    b.extend_from_slice(&feed_id.to_le_bytes());
    b.push(3); // num_properties
    b.push(0); // property: price
    b.extend_from_slice(&(price as u64).to_le_bytes());
    b.push(4); // property: exponent
    b.extend_from_slice(&(exponent as u16).to_le_bytes());
    b.push(12); // property: feed_update_timestamp
    match feed_ts_micros {
        Some(ts) => {
            b.push(1); // exists = true
            b.extend_from_slice(&ts.to_le_bytes());
        }
        None => b.push(0), // exists = false
    }
    b
}

/// Register a fresh Stellar asset contract and mint `amount` of it to
/// `to`. Returns the token's contract address.
pub fn fund(env: &Env, admin: &Address, to: &Address, amount: i128) -> Address {
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    mint(env, &token_id, to, amount);
    token_id
}

/// Events published by the last contract call, oldest first, as
/// `(contract, topics, data)`.
pub fn events(env: &Env) -> std::vec::Vec<(Address, Vec<Val>, Val)> {
    let val = |v: &xdr::ScVal| Val::try_from_val(env, v).expect("event value");
    env.events()
        .all()
        .events()
        .iter()
        .map(|event| {
            let xdr::ContractEventBody::V0(body) = &event.body;
            let mut topics = Vec::new(env);
            for topic in body.topics.iter() {
                topics.push_back(val(topic));
            }
            let id = event.contract_id.clone().expect("contract event");
            let contract = Address::try_from_val(env, &xdr::ScAddress::Contract(id)).expect("contract address");
            (contract, topics, val(&body.data))
        })
        .collect()
}

/// Mint `amount` of an existing Stellar asset contract's token to `to`.
pub fn mint(env: &Env, token_id: &Address, to: &Address, amount: i128) {
    token::StellarAssetClient::new(env, token_id).mint(to, &amount);
}

/// Create a fresh funded account: a random address holding `amount` of a new
/// asset. Returns `(holder, token_id)`.
pub fn funded_account(env: &Env, amount: i128) -> (Address, Address) {
    let admin = Address::generate(env);
    let holder = Address::generate(env);
    let token_id = fund(env, &admin, &holder, amount);
    (holder, token_id)
}

#[cfg(test)]
mod test {
    use super::*;
    use polaris_mock_redstone::TESTNET_NETWORK_ID;
    use soroban_sdk::Bytes;

    #[test]
    fn payload_layout_with_and_without_the_feed_timestamp() {
        let with = build_payload(100, 5, -8, 7);
        let without = build_payload_with_feed_ts(100, 5, -8, 7, None);
        assert_eq!(with.len(), 41);
        assert_eq!(without.len(), 33);
        assert_eq!(with[..32], without[..32]);
        assert_eq!((with[32], without[32]), (1, 0));
        assert_eq!(with[33..], 7u64.to_le_bytes());
    }

    #[test]
    fn registered_mocks_are_usable() {
        let env = Env::default();
        let lazer = register_lazer(&env);
        let sep40 = register_sep40(&env);
        assert_eq!(env.ledger().network_id().to_array(), TESTNET_NETWORK_ID);

        let data = Bytes::from_slice(&env, &build_payload(100, 5, -8, 7));
        assert_eq!(
            mock_lazer::MockLazerClient::new(&env, &lazer).verify_update(&data),
            data
        );
        let client = mock_sep40::MockSep40Client::new(&env, &sep40);
        assert_eq!(client.decimals(), SEP40_DECIMALS);
        assert_eq!(client.resolution(), 300);
    }
}
