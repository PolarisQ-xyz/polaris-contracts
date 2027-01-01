#![no_std]

//! Testnet-only stand-in for RedStone's real Stellar SEP-40 wrapper
//! contract (mainnet-only — see `polaris-contracts/README.md`'s "A third
//! oracle: RedStone" — confirmed live there against the real
//! `CBMGLKUQZVSAIL5CPDDAWSUY7MAKXISHMOZEVLMBUWBMFGHRJSR4WYRF`).
//!
//! `contracts/perpetual`'s `PriceOracleConfig` requires *both* the
//! Reflector and RedStone legs whenever a `price_oracle` is configured at
//! all (no Reflector-only option — see that struct's doc comment); since
//! RedStone genuinely doesn't exist on testnet, exercising
//! `record_price_checkpoint` there at all needs *some* SEP-40-shaped
//! contract standing in for the RedStone leg. This is exactly the same
//! "mock the third-party interface, not the logic under test" shape as
//! `contracts/mock-lazer` already established for Pyth Lazer — reusing the
//! canonical `polaris_ctf_math::sep40::{Asset, PriceData}` types (not
//! redeclaring them) so it's wire-compatible with the exact same
//! `Sep40Client` every real leg uses.
//!
//! Unlike Reflector's real testnet oracle (which updates itself on its own
//! ~300s cadence), this mock only ever returns whatever `set_price` last
//! set for that asset — nothing pushes fresh data into it automatically.
//! Setters require the auth of the admin given at construction. Whoever exercises `record_price_checkpoint` against a perpetual configured
//! with this contract is responsible for calling `set_price` with a fresh
//! timestamp first (see `polaris-oracle`'s checkpoint endpoint). Prices are
//! keyed by `Asset`, so a config pointing at the wrong asset gets `None`
//! rather than another asset's price.
//!
//! MUST NEVER be deployed to mainnet or wired into anything but a
//! deliberately-testnet-only setup — a real perpetual pointed at this
//! contract would accept an operator-supplied price with no independent
//! corroboration at all, defeating the entire point of a third oracle leg.
//! Every entrypoint enforces this on-chain: it panics unless the ledger's
//! network ID is testnet's (see `require_testnet`), so even a perpetual wired
//! to this contract on mainnet can never read a price from it.

use polaris_ctf_math::sep40::{Asset, PriceData};
use soroban_sdk::{contract, contractimpl, symbol_short, Address, Env, Map, Symbol};

const ADMIN_KEY: Symbol = symbol_short!("admin");
const PRICES_KEY: Symbol = symbol_short!("px");
/// Each past print, for `price`: its own temporary entry, keyed by
/// `(HISTORY_KEY, epoch, asset, timestamp)`, so old ones expire by themselves.
const HISTORY_KEY: Symbol = symbol_short!("hist");
/// Bumped by `set_none`, which makes every earlier print unreachable.
const EPOCH_KEY: Symbol = symbol_short!("epoch");
/// About a day at 5s per ledger, like the real feed's own retention.
const HISTORY_TTL: u32 = 17_280;
const DECIMALS_KEY: Symbol = symbol_short!("dec");
const RESOLUTION_KEY: Symbol = symbol_short!("res");

/// Matches the real RedStone wrapper's live-confirmed `decimals()` (8) —
/// see the README section referenced above — used unless overridden.
const DEFAULT_DECIMALS: u32 = 8;
/// The real wrapper's `resolution()` was confirmed live as 43200s (12h);
/// this mock defaults far lower so a testnet `max_staleness_secs` doesn't
/// need to accommodate a half-day-stale reading just to pass
/// `initialize`'s validation.
const DEFAULT_RESOLUTION_SECS: u32 = 300;
/// Same bump window used across this workspace — see #11.
const BUMP_TO: u32 = 535_680;
const BUMP_THRESHOLD: u32 = 500_000;

/// SHA-256 of the Stellar testnet passphrase
/// `Test SDF Network ; September 2015` — the only network this mock runs on.
/// Futurenet and standalone networks use different passphrases and are
/// refused too.
pub const TESTNET_NETWORK_ID: [u8; 32] = [
    0xce, 0xe0, 0x30, 0x2d, 0x59, 0x84, 0x4d, 0x32, 0xbd, 0xca, 0x91, 0x5c, 0x82, 0x03, 0xdd, 0x44, 0xb3, 0x3f, 0xbb,
    0x7e, 0xdc, 0x19, 0x05, 0x1e, 0xa3, 0x7a, 0xbe, 0xdf, 0x28, 0xec, 0xd4, 0x72,
];

/// Panics unless the ledger's network ID is the testnet passphrase hash.
/// See #80 — this is the on-chain half of "never deploy to mainnet".
fn require_testnet(env: &Env) {
    assert!(
        env.ledger().network_id().to_array() == TESTNET_NETWORK_ID,
        "mock-redstone: refusing to run outside testnet"
    );
}

fn touch(env: &Env) {
    env.storage().instance().extend_ttl(BUMP_THRESHOLD, BUMP_TO);
}

/// Every setter is admin-only: the testnet instance is shared, and one
/// stray `set_decimals` would permanently break checkpoints for every
/// perpetual that pinned the old value.
fn require_admin(env: &Env) {
    let admin: Address = env
        .storage()
        .instance()
        .get(&ADMIN_KEY)
        .expect("admin set at construction");
    admin.require_auth();
}

#[contract]
pub struct MockRedstone;

#[contractimpl]
impl MockRedstone {
    /// `admin` is the only address that may call the setters; it can't be
    /// changed afterwards. For the shared testnet instance this is
    /// `polaris-oracle`'s signing account.
    pub fn __constructor(env: Env, admin: Address) {
        env.storage().instance().set(&ADMIN_KEY, &admin);
        touch(&env);
    }

    /// Requires the admin's auth, like every other setter here.
    ///
    /// Keyed by `asset`, exactly like the real SEP-40 providers: a price set
    /// for one asset is invisible to `lastprice` for any other, so a
    /// mis-configured `OracleFeedConfig.asset` fails a test instead of
    /// silently passing.
    pub fn set_price(env: Env, asset: Asset, price: i128, timestamp: u64) {
        require_testnet(&env);
        require_admin(&env);
        let mut prices = Self::prices(&env);
        prices.set(asset.clone(), (price, timestamp));
        env.storage().instance().set(&PRICES_KEY, &prices);
        let key = (HISTORY_KEY, Self::epoch(&env), asset, timestamp);
        env.storage().temporary().set(&key, &price);
        env.storage().temporary().extend_ttl(&key, HISTORY_TTL, HISTORY_TTL);
        touch(&env);
    }

    /// Clears every asset's price — the mock is a single shared instance, so
    /// "no price yet" is a whole-contract state, not a per-asset one.
    pub fn set_none(env: Env) {
        require_testnet(&env);
        require_admin(&env);
        env.storage().instance().remove(&PRICES_KEY);
        env.storage().instance().set(&EPOCH_KEY, &(Self::epoch(&env) + 1));
        touch(&env);
    }

    pub fn set_decimals(env: Env, decimals: u32) {
        require_testnet(&env);
        require_admin(&env);
        env.storage().instance().set(&DECIMALS_KEY, &decimals);
        touch(&env);
    }

    pub fn set_resolution(env: Env, resolution: u32) {
        require_testnet(&env);
        require_admin(&env);
        env.storage().instance().set(&RESOLUTION_KEY, &resolution);
        touch(&env);
    }

    pub fn lastprice(env: Env, asset: Asset) -> Option<PriceData> {
        require_testnet(&env);
        Self::prices(&env)
            .get(asset)
            .map(|(price, timestamp)| PriceData { price, timestamp })
    }

    /// The print stamped exactly `timestamp`, like the real providers'
    /// SEP-40 `price`. Later prints don't hide it.
    pub fn price(env: Env, asset: Asset, timestamp: u64) -> Option<PriceData> {
        require_testnet(&env);
        env.storage()
            .temporary()
            .get(&(HISTORY_KEY, Self::epoch(&env), asset, timestamp))
            .map(|price| PriceData { price, timestamp })
    }

    pub fn decimals(env: Env) -> u32 {
        require_testnet(&env);
        env.storage().instance().get(&DECIMALS_KEY).unwrap_or(DEFAULT_DECIMALS)
    }

    pub fn resolution(env: Env) -> u32 {
        require_testnet(&env);
        env.storage()
            .instance()
            .get(&RESOLUTION_KEY)
            .unwrap_or(DEFAULT_RESOLUTION_SECS)
    }

    fn epoch(env: &Env) -> u32 {
        env.storage().instance().get(&EPOCH_KEY).unwrap_or(0)
    }

    fn prices(env: &Env) -> Map<Asset, (i128, u64)> {
        env.storage()
            .instance()
            .get(&PRICES_KEY)
            .unwrap_or_else(|| Map::new(env))
    }
}

#[cfg(test)]
mod test {
    extern crate std;

    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke},
        Address, Bytes, IntoVal, Val, Vec,
    };

    fn env_on(passphrase: &str) -> Env {
        let env = Env::default();
        let network_id = env.crypto().sha256(&Bytes::from_slice(&env, passphrase.as_bytes()));
        env.ledger().set_network_id(network_id.to_array());
        env
    }

    fn testnet_env() -> Env {
        env_on("Test SDF Network ; September 2015")
    }

    #[test]
    fn every_entrypoint_panics_off_testnet() {
        for passphrase in [
            "Public Global Stellar Network ; September 2015",
            "Test SDF Future Network ; October 2022",
            "Standalone Network ; February 2017",
        ] {
            let env = env_on(passphrase);
            env.mock_all_auths(); // so only the network check can refuse
            let id = env.register(MockRedstone, (Address::generate(&env),));
            let client = MockRedstoneClient::new(&env, &id);
            let asset = Asset::Other(Symbol::new(&env, "XLM"));

            assert!(
                client.try_set_price(&asset, &1, &1).is_err(),
                "set_price on {passphrase}"
            );
            assert!(client.try_set_none().is_err(), "set_none on {passphrase}");
            assert!(client.try_set_decimals(&14).is_err(), "set_decimals on {passphrase}");
            assert!(
                client.try_set_resolution(&600).is_err(),
                "set_resolution on {passphrase}"
            );
            assert!(client.try_lastprice(&asset).is_err(), "lastprice on {passphrase}");
            assert!(client.try_price(&asset, &1).is_err(), "price on {passphrase}");
            assert!(client.try_decimals().is_err(), "decimals on {passphrase}");
            assert!(client.try_resolution().is_err(), "resolution on {passphrase}");
        }
    }

    fn setup() -> (Env, Address, MockRedstoneClient<'static>) {
        let env = testnet_env();
        let admin = Address::generate(&env);
        let id = env.register(MockRedstone, (admin.clone(),));
        let client = MockRedstoneClient::new(&env, &id);
        (env, admin, client)
    }

    /// Whether each setter succeeds when only `signer` authorizes it.
    fn setter_results(env: &Env, client: &MockRedstoneClient, signer: &Address) -> [bool; 4] {
        let asset = Asset::Other(Symbol::new(env, "XLM"));
        let auth = |fn_name: &'static str, args: Vec<Val>| {
            env.mock_auths(&[MockAuth {
                address: signer,
                invoke: &MockAuthInvoke {
                    contract: &client.address,
                    fn_name,
                    args,
                    sub_invokes: &[],
                },
            }]);
        };
        auth("set_price", (asset.clone(), 5i128, 7u64).into_val(env));
        let price = client.try_set_price(&asset, &5, &7).is_ok();
        auth("set_decimals", (9u32,).into_val(env));
        let decimals = client.try_set_decimals(&9).is_ok();
        auth("set_resolution", (600u32,).into_val(env));
        let resolution = client.try_set_resolution(&600).is_ok();
        auth("set_none", ().into_val(env));
        let none = client.try_set_none().is_ok();
        [price, decimals, resolution, none]
    }

    #[test]
    fn setters_accept_the_admin() {
        let (env, admin, client) = setup();
        assert_eq!(setter_results(&env, &client, &admin), [true; 4]);
    }

    #[test]
    fn setters_reject_a_non_admin() {
        let (env, _, client) = setup();
        let stranger = Address::generate(&env);
        assert_eq!(setter_results(&env, &client, &stranger), [false; 4]);
        assert_eq!(client.decimals(), DEFAULT_DECIMALS);
        assert_eq!(client.resolution(), DEFAULT_RESOLUTION_SECS);
        assert_eq!(client.lastprice(&Asset::Other(Symbol::new(&env, "XLM"))), None);
    }

    #[test]
    fn returns_none_until_a_price_is_set_then_echoes_it_back() {
        let (env, _, client) = setup();
        env.mock_all_auths();
        let asset = Asset::Stellar(Address::generate(&env));

        assert_eq!(client.lastprice(&asset), None);

        client.set_price(&asset, &123_456i128, &1_000u64);
        assert_eq!(
            client.lastprice(&asset),
            Some(PriceData {
                price: 123_456,
                timestamp: 1_000
            })
        );
        assert_eq!(client.decimals(), DEFAULT_DECIMALS);
        assert_eq!(client.resolution(), DEFAULT_RESOLUTION_SECS);
    }

    #[test]
    fn price_reads_one_exact_print_even_after_a_later_one() {
        let (env, _, client) = setup();
        env.mock_all_auths();
        let asset = Asset::Other(Symbol::new(&env, "XLM"));
        client.set_price(&asset, &11, &300);
        client.set_price(&asset, &99, &600);

        assert_eq!(client.price(&asset, &300).map(|p| p.price), Some(11));
        assert_eq!(client.price(&asset, &301), None);
        assert_eq!(client.lastprice(&asset).map(|p| p.price), Some(99));

        client.set_none();
        assert_eq!(client.price(&asset, &300), None);
    }

    #[test]
    fn prices_are_keyed_by_asset() {
        let (env, _, client) = setup();
        env.mock_all_auths();
        let priced = Asset::Stellar(Address::generate(&env));
        let other = Asset::Other(Symbol::new(&env, "XLM"));

        client.set_price(&priced, &123_456i128, &1_000u64);
        assert_eq!(
            client.lastprice(&priced),
            Some(PriceData {
                price: 123_456,
                timestamp: 1_000
            })
        );
        assert_eq!(
            client.lastprice(&other),
            None,
            "an unpriced asset must not see another asset's price"
        );
    }

    #[test]
    fn set_decimals_and_set_resolution_override_the_defaults() {
        let (env, _, client) = setup();
        env.mock_all_auths();

        client.set_decimals(&14);
        client.set_resolution(&600);
        assert_eq!(client.decimals(), 14);
        assert_eq!(client.resolution(), 600);
    }

    #[test]
    fn set_none_clears_a_previously_set_price() {
        let (env, _, client) = setup();
        env.mock_all_auths();
        let asset = Asset::Other(Symbol::new(&env, "XLM"));

        client.set_price(&asset, &1, &1);
        assert!(client.lastprice(&asset).is_some());
        client.set_none();
        assert_eq!(client.lastprice(&asset), None);
    }
}
