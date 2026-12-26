#![no_std]

//! Testnet-only stand-in for the real `pyth-lazer-stellar` verifier contract.
//!
//! `verify_update` normally checks an ECDSA signature over the payload and
//! returns the verified bytes unchanged; this mock skips verification
//! entirely and echoes the payload straight back, so settlement logic can be
//! exercised end-to-end on testnet without real Pyth Lazer signatures.
//!
//! MUST NEVER be deployed to mainnet — a real market pointed at this
//! contract would accept an attacker-supplied price with no signature check
//! at all. Deploy tooling must refuse to wire this contract in as a
//! market's `lazer_contract` outside testnet.
//!
//! # Payload byte layout
//!
//! Because this mock echoes whatever it is given, the bytes an operator
//! submits must already be in the wire format the real
//! `pyth-lazer-stellar-sdk` parser expects — `polaris-market::settle` and
//! `polaris-perpetual::record_price_checkpoint` both parse the echoed bytes
//! with that SDK, not with anything this crate defines. The layout below is
//! the subset those two call sites read; every integer is **little-endian**
//! and there is no padding or alignment between fields.
//!
//! ```text
//! offset  size  field
//! 0       4     magic                 u32 = 2_479_346_549 (0x93C7_D375)
//! 4       8     timestamp             u64, microseconds since Unix epoch
//! 12      1     channel               u8  (3 = FixedRate200ms)
//! 13      1     num_feeds             u8  (1 for a single-feed payload)
//! 14      4     feed_id               u32
//! 18      1     num_properties        u8  (3 for the properties below)
//! 19      1     property id 0         u8  = 0 (price)
//! 20      8     price                 i64, raw value: USD = price * 10^exponent
//! 28      1     property id 4         u8  = 4 (exponent)
//! 29      2     exponent              i16, base-10 power of ten
//! 31      1     property id 12        u8  = 12 (feed_update_timestamp)
//! 32      1     exists                u8  = 1 (the property is present)
//! 33      8     feed_update_timestamp u64, microseconds since Unix epoch
//! ```
//!
//! Total length: 41 bytes. `price` and `exponent` are signed and are
//! transmitted as their two's-complement bit pattern (`price as u64`,
//! `exponent as u16`); the parser reads them back as `i64`/`i16`. Units:
//! `price * 10^exponent` is the USD price, so `price = 1234_500_000`,
//! `exponent = -8` means $12.345. Both timestamps are **microseconds**;
//! the consuming contracts divide by 1_000_000 and then require the result
//! to be within `PRICE_FRESHNESS_WINDOW_SECS` (300s) of the ledger time
//! (perpetual) or of the market's expiry (market), so a payload built for
//! one ledger will not settle later.
//!
//! ## Worked example
//!
//! `feed_id = 100`, `price = 1234_500_000` ($12.345), `exponent = -8`,
//! `ts = 1_700_000_000_000_000` µs (2023-11-14T22:13:20Z):
//!
//! ```text
//! 75 d3 c7 93                          magic 2_479_346_549, LE
//! 00 40 1e 18 24 0a 06 00              ts 1_700_000_000_000_000, LE
//! 03                                   channel = FixedRate200ms
//! 01                                   num_feeds = 1
//! 64 00 00 00                          feed_id = 100, LE
//! 03                                   num_properties = 3
//! 00                                   property: price
//! a0 f9 94 49 00 00 00 00              price = 1234_500_000, LE
//! 04                                   property: exponent
//! f8 ff                                exponent = -8, LE (two's complement)
//! 0c                                   property: feed_update_timestamp
//! 01                                   exists = true
//! 00 40 1e 18 24 0a 06 00              feed_update_timestamp, LE
//! ```
//!
//! As one hex string:
//!
//! ```text
//! 75d3c79300401e18240a06000301640000000300a0f994490000000004f8ff0c0100401e18240a0600
//! ```
//!
//! `test::worked_example_decodes` feeds this exact string through
//! `verify_update` and then `pyth_lazer_stellar_sdk::parse_payload` — the
//! parser the consuming contracts use — and asserts the values above, so an
//! SDK wire-format change fails that test.
//!
//! # Accepted networks
//!
//! `verify_update` panics unless the ledger's network ID is the SHA-256 of
//! exactly this passphrase:
//!
//! - `Test SDF Network ; September 2015` (testnet)
//!
//! Everything else is refused, including mainnet, futurenet
//! (`Test SDF Future Network ; October 2022`) and standalone/local
//! (`Standalone Network ; February 2017`), matching `scripts/deploy.sh`,
//! which only deploys mocks to testnet. Unit tests must set the testnet
//! network ID on the test ledger.

use soroban_sdk::{contract, contractimpl, Bytes, Env};

/// SHA-256 of the Stellar *testnet* network passphrase
/// (`Test SDF Network ; September 2015`) — the value `Env::ledger().network_id()`
/// returns on testnet. Futurenet and local/sandbox networks share this same
/// passphrase, so this one hash covers all three.
const TESTNET_NETWORK_ID: [u8; 32] = [
    0xce, 0xe0, 0x30, 0x2d, 0x59, 0x84, 0x4d, 0x32, 0xbd, 0xca, 0x91, 0x5c, 0x82, 0x03, 0xdd, 0x44, 0xb3, 0x3f, 0xbb,
    0x7e, 0xdc, 0x19, 0x05, 0x1e, 0xa3, 0x7a, 0xbe, 0xdf, 0x28, 0xec, 0xd4, 0x72,
];

/// Panics unless the ledger's network ID is the testnet passphrase hash.
/// See #80 — this is the on-chain half of "never deploy to mainnet".
fn require_testnet(env: &Env) {
    assert!(
        env.ledger().network_id().to_array() == TESTNET_NETWORK_ID,
        "mock-lazer: refusing to run outside testnet"
    );
}

/// Same bump window used across this workspace — see #11. This contract
/// writes no instance *storage* at all, but the instance ledger entry
/// itself (which also holds the deployed executable) still has its own
/// TTL independent of whether any storage key is ever set — extending it
/// on every call is the only thing standing between this contract and
/// archival if it goes untouched long enough.
const BUMP_TO: u32 = 535_680;
const BUMP_THRESHOLD: u32 = 500_000;

#[contract]
pub struct MockLazer;

#[contractimpl]
impl MockLazer {
    pub fn verify_update(env: Env, data: Bytes) -> Bytes {
        require_testnet(&env);
        env.storage().instance().extend_ttl(BUMP_THRESHOLD, BUMP_TO);
        data
    }
}

#[cfg(test)]
mod test {
    extern crate std;

    use super::*;
    use pyth_lazer_stellar_sdk::{parse_payload, Channel};
    use soroban_sdk::testutils::Ledger as _;

    fn setup(passphrase: &str) -> (Env, MockLazerClient<'static>) {
        let env = Env::default();
        let network_id = env.crypto().sha256(&Bytes::from_slice(&env, passphrase.as_bytes()));
        env.ledger().set_network_id(network_id.to_array());
        let id = env.register(MockLazer, ());
        let client = MockLazerClient::new(&env, &id);
        (env, client)
    }

    const TESTNET: &str = "Test SDF Network ; September 2015";

    #[test]
    fn echoes_payload_unchanged_on_testnet() {
        let (env, client) = setup(TESTNET);
        assert_eq!(env.ledger().network_id().to_array(), TESTNET_NETWORK_ID);
        let data = Bytes::from_slice(&env, &[1, 2, 3, 4, 5]);
        assert_eq!(client.verify_update(&data), data);
    }

    #[test]
    #[should_panic(expected = "refusing to run outside testnet")]
    fn refuses_mainnet() {
        let (env, client) = setup("Public Global Stellar Network ; September 2015");
        client.verify_update(&Bytes::new(&env));
    }

    #[test]
    #[should_panic(expected = "refusing to run outside testnet")]
    fn refuses_futurenet() {
        let (env, client) = setup("Test SDF Future Network ; October 2022");
        client.verify_update(&Bytes::new(&env));
    }

    #[test]
    #[should_panic(expected = "refusing to run outside testnet")]
    fn refuses_standalone() {
        let (env, client) = setup("Standalone Network ; February 2017");
        client.verify_update(&Bytes::new(&env));
    }

    /// The hex string from the module doc's worked example, decoded with the
    /// SDK's own parser — fails if the SDK's wire format changes.
    #[test]
    fn worked_example_decodes() {
        let (env, client) = setup(TESTNET);

        let hex = "75d3c79300401e18240a06000301640000000300a0f994490000000004f8ff0c0100401e18240a0600";
        let mut raw = [0u8; 41];
        assert_eq!(hex.len(), raw.len() * 2);
        for (i, byte) in raw.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        let echoed = client.verify_update(&Bytes::from_slice(&env, &raw));
        let update = parse_payload(&echoed).expect("SDK must parse the documented payload");

        assert_eq!(update.timestamp, 1_700_000_000_000_000);
        assert!(matches!(update.channel, Channel::FixedRate200ms));
        assert_eq!(update.feeds.len(), 1);
        let feed = &update.feeds[0];
        assert_eq!(feed.feed_id, 100);
        assert_eq!(feed.price, Some(1_234_500_000));
        assert_eq!(feed.exponent, Some(-8));
        assert_eq!(feed.feed_update_timestamp, Some(1_700_000_000_000_000));
    }
}
