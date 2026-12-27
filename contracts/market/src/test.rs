#![cfg(test)]
extern crate std;

use super::*;
use polaris_test_utils::{build_payload, build_payload_with_feed_ts, mock_sep40, register_lazer, register_sep40};
use soroban_sdk::testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, Events as _, Ledger};
use soroban_sdk::{symbol_short, token, Address, Env, IntoVal, Symbol, TryFromVal, Val};

const FEED_ID: u32 = 100; // XLM/USD, testnet placeholder
const DAY: u64 = 86_400;
/// Matches the real Reflector testnet oracle's own `decimals()`, confirmed
/// live via the `stellar` CLI before writing any of this — see the plan
/// doc / README for the exact call.
const REFLECTOR_DECIMALS: u32 = 14;
const REFLECTOR_RESOLUTION_SECS: u32 = 300;
const REFLECTOR_MAX_STALENESS_SECS: u64 = 600; // comfortably above resolution
const REFLECTOR_TOLERANCE_BPS: u32 = 150; // matches the off-chain Lazer-vs-Hermes check's figure

pub(crate) struct Harness {
    pub(crate) env: Env,
    pub(crate) market_id: Address,
    lazer_id: Address,
    reflector_id: Address,
    pub(crate) token_id: Address,
    admin: Address,
    treasury: Address,
    expiry: u64,
    grace: u64,
}

fn default_reflector_config(env: &Env, reflector_id: &Address) -> OracleFeedConfig {
    OracleFeedConfig {
        contract: reflector_id.clone(),
        asset: polaris_ctf_math::sep40::Asset::Other(Symbol::new(env, "XLM")),
        max_staleness_secs: REFLECTOR_MAX_STALENESS_SECS,
        tolerance_bps: REFLECTOR_TOLERANCE_BPS,
    }
}

/// RedStone's real Stellar SEP-40 wrapper keys XLM under
/// `Asset::Stellar(<native XLM SAC address>)`, not `Asset::Other("XLM")`
/// like Reflector — confirmed live against the real mainnet contract, see
/// this repo's README. The mock keys prices by asset, so this must match
/// exactly what `set_redstone_price_cents` prices. Use the mock's own
/// contract address as a deterministic stand-in for that SAC address so
/// every `default_redstone_config` call for the same instance agrees.
fn default_redstone_config(_env: &Env, redstone_id: &Address) -> OracleFeedConfig {
    OracleFeedConfig {
        contract: redstone_id.clone(),
        asset: polaris_ctf_math::sep40::Asset::Stellar(redstone_id.clone()),
        max_staleness_secs: REFLECTOR_MAX_STALENESS_SECS,
        tolerance_bps: REFLECTOR_TOLERANCE_BPS,
    }
}

pub(crate) fn setup(strike_cents: i128, initial_liquidity: i128) -> Harness {
    setup_with_fees(strike_cents, initial_liquidity, 100, 20)
}

/// `setup` with an explicit fee curve — for the degenerate configs
/// (`min == base`, and `base == 0`) that `initialize` also accepts.
fn setup_with_fees(strike_cents: i128, initial_liquidity: i128, base_fee_bps: u32, min_fee_bps: u32) -> Harness {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);

    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);

    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    let token_admin = token::StellarAssetClient::new(&env, &token_id);

    let lazer_id = register_lazer(&env);
    let reflector_id = register_sep40(&env);
    let market_id = env.register(PolarisMarket, ());

    let expiry = env.ledger().timestamp() + DAY;
    let grace = 3_600u64;

    token_admin.mint(&admin, &(initial_liquidity * 1000));

    // `initialize` now rejects an oracle with no price for the configured
    // asset, so seed one before it runs.
    mock_sep40::MockSep40Client::new(&env, &reflector_id).set_price(
        &default_reflector_config(&env, &reflector_id).asset,
        &(1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &env.ledger().timestamp(),
    );

    let client = PolarisMarketClient::new(&env, &market_id);
    client.initialize(
        &admin,
        &token_id,
        &strike_cents,
        &expiry,
        &grace,
        &lazer_id,
        &FEED_ID,
        &base_fee_bps,
        &min_fee_bps,
        &treasury,
        &initial_liquidity,
        &default_reflector_config(&env, &reflector_id),
        &None, // no RedStone leg — matches every real testnet market today
    );

    Harness {
        env,
        market_id,
        lazer_id,
        reflector_id,
        token_id,
        admin,
        treasury,
        expiry,
        grace,
    }
}

/// Like `setup`, but also configures a RedStone leg — for the handful of
/// tests specifically about unanimous 3-way corroboration. Kept separate
/// from `setup` (duplicated, not parameterized) so the ~30 existing tests
/// that call `setup` stay byte-identical proof that an unconfigured
/// RedStone leg changes nothing — the regression bar this whole feature
/// is built around.
fn setup_with_redstone(strike_cents: i128, initial_liquidity: i128) -> (Harness, Address) {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);

    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);

    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    let token_admin = token::StellarAssetClient::new(&env, &token_id);

    let lazer_id = register_lazer(&env);
    let reflector_id = register_sep40(&env);
    let redstone_id = register_sep40(&env);
    let market_id = env.register(PolarisMarket, ());

    let expiry = env.ledger().timestamp() + DAY;
    let grace = 3_600u64;

    token_admin.mint(&admin, &(initial_liquidity * 1000));

    // Both legs must have a price for the configured asset before
    // `initialize` accepts them.
    mock_sep40::MockSep40Client::new(&env, &reflector_id).set_price(
        &default_reflector_config(&env, &reflector_id).asset,
        &(1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &env.ledger().timestamp(),
    );
    mock_sep40::MockSep40Client::new(&env, &redstone_id).set_price(
        &default_redstone_config(&env, &redstone_id).asset,
        &(1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &env.ledger().timestamp(),
    );

    let client = PolarisMarketClient::new(&env, &market_id);
    client.initialize(
        &admin,
        &token_id,
        &strike_cents,
        &expiry,
        &grace,
        &lazer_id,
        &FEED_ID,
        &100u32,
        &20u32,
        &treasury,
        &initial_liquidity,
        &default_reflector_config(&env, &reflector_id),
        &Some(default_redstone_config(&env, &redstone_id)),
    );

    (
        Harness {
            env,
            market_id,
            lazer_id,
            reflector_id,
            token_id,
            admin,
            treasury,
            expiry,
            grace,
        },
        redstone_id,
    )
}

pub(crate) fn fund(h: &Harness, who: &Address, amount: i128) {
    token::StellarAssetClient::new(&h.env, &h.token_id).mint(who, &amount);
}

/// The solvency invariant every redeem must preserve: the market's real
/// collateral balance always equals the outstanding `total_supply` (the
/// number of shares still redeemable), so no holder can ever be starved by
/// an earlier holder's payout.
pub(crate) fn assert_solvent(h: &Harness) {
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let m = client.get_market();
    let balance = token::Client::new(&h.env, &h.token_id).balance(&h.market_id);
    assert_eq!(
        balance, m.total_supply,
        "market collateral balance must equal remaining total_supply"
    );
    assert!(balance >= 0, "market collateral balance must never go negative");
}

/// Sets the mock Reflector's price to exactly agree with `cents` (converted
/// through the same `REFLECTOR_DECIMALS` scaling `reflector_price_to_cents`
/// inverts), timestamped at the current ledger time — for tests that need
/// `settle` to pass the cross-check without being *about* the cross-check
/// itself.
fn set_reflector_price_cents(h: &Harness, cents: i128) {
    let client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    let price = cents * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let asset = default_reflector_config(&h.env, &h.reflector_id).asset;
    client.set_price(&asset, &price, &last_reflector_boundary(h));
}

/// The Reflector resolution boundary `settle_via_reflector` reads: the last
/// multiple of `resolution` at or before both `now` and `expiry`.
fn last_reflector_boundary(h: &Harness) -> u64 {
    let t = h.env.ledger().timestamp().min(h.expiry);
    let res = REFLECTOR_RESOLUTION_SECS as u64;
    t - t % res
}

/// Same conversion as `set_reflector_price_cents`, for the RedStone leg —
/// `redstone_id` isn't part of `Harness` (only `setup_with_redstone`'s
/// tests use it), so it's passed explicitly.
fn set_redstone_price_cents(env: &Env, redstone_id: &Address, cents: i128) {
    let client = mock_sep40::MockSep40Client::new(env, redstone_id);
    let price = cents * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let asset = default_redstone_config(env, redstone_id).asset;
    client.set_price(&asset, &price, &env.ledger().timestamp());
}

// ---------- initialize ----------

#[test]
fn init_rejects_bad_params() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = register_lazer(&env);
    let reflector_id = register_sep40(&env);
    let reflector_config = default_reflector_config(&env, &reflector_id);
    let expiry = env.ledger().timestamp() + DAY;

    let bad_strike = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_strike);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &0i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidStrikePrice))
    );

    let bad_expiry = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_expiry);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &1u64,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidExpiry))
    );

    let bad_fee = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_fee);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &1001u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidFeeBps))
    );

    let bad_fee_range = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_fee_range);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &50u32,
            &100u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidFeeBps)),
        "min_fee_bps > base_fee_bps must be rejected"
    );

    let bad_reflector = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_reflector);
    let too_narrow = OracleFeedConfig {
        contract: reflector_id.clone(),
        asset: polaris_ctf_math::sep40::Asset::Other(Symbol::new(&env, "XLM")),
        max_staleness_secs: REFLECTOR_RESOLUTION_SECS as u64 - 1, // narrower than resolution()
        tolerance_bps: REFLECTOR_TOLERANCE_BPS,
    };
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &too_narrow,
            &None
        ),
        Err(Ok(Error::InvalidReflectorConfig)),
        "a staleness window narrower than Reflector's own update resolution must be rejected"
    );

    let bad_redstone = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_redstone);
    let redstone_id = register_sep40(&env);
    let redstone_too_narrow = OracleFeedConfig {
        contract: redstone_id.clone(),
        asset: polaris_ctf_math::sep40::Asset::Stellar(Address::generate(&env)),
        max_staleness_secs: REFLECTOR_RESOLUTION_SECS as u64 - 1,
        tolerance_bps: REFLECTOR_TOLERANCE_BPS,
    };
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &Some(redstone_too_narrow),
        ),
        Err(Ok(Error::InvalidRedstoneConfig)),
        "same staleness-vs-resolution validation applies to an optionally-configured RedStone leg"
    );

    // An oversize window is rejected on each leg: the staleness comparison
    // adds it to an oracle-supplied timestamp, so an unbounded value could
    // overflow `u64` and trap every settle.
    let oversize_reflector = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &oversize_reflector);
    let reflector_too_wide = OracleFeedConfig {
        contract: reflector_id.clone(),
        asset: polaris_ctf_math::sep40::Asset::Other(Symbol::new(&env, "XLM")),
        max_staleness_secs: MAX_STALENESS_SECS + 1,
        tolerance_bps: REFLECTOR_TOLERANCE_BPS,
    };
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_too_wide,
            &None
        ),
        Err(Ok(Error::InvalidReflectorConfig)),
        "a staleness window above MAX_STALENESS_SECS must be rejected"
    );

    let oversize_redstone = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &oversize_redstone);
    let redstone_too_wide = OracleFeedConfig {
        contract: redstone_id.clone(),
        asset: polaris_ctf_math::sep40::Asset::Stellar(Address::generate(&env)),
        max_staleness_secs: u64::MAX,
        tolerance_bps: REFLECTOR_TOLERANCE_BPS,
    };
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &Some(redstone_too_wide),
        ),
        Err(Ok(Error::InvalidRedstoneConfig)),
        "same oversize cap applies to an optionally-configured RedStone leg"
    );

    let bad_feed = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_feed);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &0u32,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidFeedId)),
        "feed id 0 is the unset-field value, not a real Lazer feed"
    );

    let bad_grace = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_grace);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &0u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidGracePeriod)),
        "grace period 0 would make cancel() immediately permissionless"
    );

    let bad_liquidity = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_liquidity);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &0i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidLiquidity)),
        "an empty pool has no constant-product price"
    );

    // `decimals()` is checked live at init and pinned; out-of-range values
    // must fail before any liquidity is pulled.
    let reflector_client = mock_sep40::MockSep40Client::new(&env, &reflector_id);
    reflector_client.set_decimals(&1u32);
    let bad_reflector_decimals = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_reflector_decimals);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::ReflectorDecimalsOutOfRange))
    );
    reflector_client.set_decimals(&REFLECTOR_DECIMALS);

    let redstone_decimals_config = default_redstone_config(&env, &redstone_id);
    let redstone_client = mock_sep40::MockSep40Client::new(&env, &redstone_id);
    let price = 1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let ts = env.ledger().timestamp();
    mock_sep40::MockSep40Client::new(&env, &reflector_id).set_price(
        &default_reflector_config(&env, &reflector_id).asset,
        &price,
        &ts,
    );
    redstone_client.set_price(&redstone_decimals_config.asset, &price, &ts);
    redstone_client.set_decimals(&31u32);
    let bad_redstone_decimals = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_redstone_decimals);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &default_reflector_config(&env, &reflector_id),
            &Some(redstone_decimals_config),
        ),
        Err(Ok(Error::RedstoneDecimalsOutOfRange))
    );
}

#[test]
fn init_rejects_oracle_with_no_price_for_the_asset() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = register_lazer(&env);
    let reflector_id = register_sep40(&env);
    let redstone_id = register_sep40(&env);
    let expiry = env.ledger().timestamp() + DAY;
    let price = 1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let ts = env.ledger().timestamp();

    // Reflector leg has no price at all.
    let no_reflector_price = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &no_reflector_price);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &default_reflector_config(&env, &reflector_id),
            &None,
        ),
        Err(Ok(Error::ReflectorPriceUnavailable)),
        "an oracle with no price for the configured asset must be rejected at init"
    );

    // Reflector priced, but the configured RedStone leg has no price.
    mock_sep40::MockSep40Client::new(&env, &reflector_id).set_price(
        &default_reflector_config(&env, &reflector_id).asset,
        &price,
        &ts,
    );
    let no_redstone_price = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &no_redstone_price);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &default_reflector_config(&env, &reflector_id),
            &Some(default_redstone_config(&env, &redstone_id)),
        ),
        Err(Ok(Error::RedstonePriceUnavailable)),
        "same check applies to an optionally-configured RedStone leg"
    );
}

#[test]
fn init_returns_the_first_failing_oracle_check_in_documented_order() {
    // Each leg below fails two checks at once (out-of-range `decimals()` and
    // no price for the asset); the documented order checks decimals first.
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = env.register(mock_lazer::MockLazer, ());
    let reflector_id = env.register(mock_sep40::MockSep40, ());
    let redstone_id = env.register(mock_sep40::MockSep40, ());
    let expiry = env.ledger().timestamp() + DAY;
    let price = 1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let ts = env.ledger().timestamp();
    let reflector_config = default_reflector_config(&env, &reflector_id);

    // Reflector leg: decimals 31 and no price.
    let reflector_client = mock_sep40::MockSep40Client::new(&env, &reflector_id);
    reflector_client.set_decimals(&31u32);
    let c = PolarisMarketClient::new(&env, &env.register(PolarisMarket, ()));
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None,
        ),
        Err(Ok(Error::ReflectorDecimalsOutOfRange)),
        "Reflector decimals are checked before its price"
    );
    reflector_client.set_decimals(&REFLECTOR_DECIMALS);

    // RedStone leg: Reflector is priced and valid; RedStone has decimals 31
    // and no price.
    reflector_client.set_price(&reflector_config.asset, &price, &ts);
    let redstone_config = default_redstone_config(&env, &redstone_id);
    mock_sep40::MockSep40Client::new(&env, &redstone_id).set_decimals(&31u32);
    let c = PolarisMarketClient::new(&env, &env.register(PolarisMarket, ()));
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &Some(redstone_config),
        ),
        Err(Ok(Error::RedstoneDecimalsOutOfRange)),
        "RedStone decimals are checked before its price, matching the Reflector leg"
    );
}

#[test]
fn init_seeds_pool_and_pulls_liquidity() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let m = client.get_market();
    assert_eq!(m.pool_yes, 10_000);
    assert_eq!(m.pool_no, 10_000);
    assert_eq!(m.total_supply, 10_000);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&h.market_id), 10_000);
    let (yes_bps, no_bps) = client.get_price();
    assert_eq!(yes_bps, 5_000);
    assert_eq!(no_bps, 5_000);
}

#[test]
fn runtime_negative_paths_return_typed_errors() {
    // NotInitialized: every entrypoint loads state first, so a fresh
    // instance reports this instead of trapping.
    let env = Env::default();
    env.mock_all_auths();
    let uninitialized = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &uninitialized);
    assert_eq!(c.try_get_fee(), Err(Ok(Error::NotInitialized)));

    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);

    // InvalidAmount: zero (and negative) sizes are rejected before any
    // token transfer or AMM math.
    assert_eq!(client.try_split(&user, &0), Err(Ok(Error::InvalidAmount)));
    assert_eq!(client.try_merge(&user, &0), Err(Ok(Error::InvalidAmount)));
    assert_eq!(
        client.try_transfer(&user, &user, &Prediction::Yes, &0),
        Err(Ok(Error::InvalidAmount))
    );

    // NotFinalized: redeem only makes sense after settle/cancel.
    assert_eq!(client.try_redeem(&user), Err(Ok(Error::NotFinalized)));

    // InvalidPayload: expiry has passed, but the payload's price is zero,
    // which the oracle parser accepts as a field yet settlement rejects.
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 0, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    assert_eq!(client.try_settle(&bytes), Err(Ok(Error::InvalidPayload)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn double_initialize_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let res = client.try_initialize(
        &h.admin,
        &h.token_id,
        &1_000_000i128,
        &h.expiry,
        &h.grace,
        &h.lazer_id,
        &FEED_ID,
        &100u32,
        &20u32,
        &h.treasury,
        &10_000i128,
        &default_reflector_config(&h.env, &h.reflector_id),
        &None,
    );
    assert_eq!(res, Err(Ok(Error::AlreadyInitialized)));
}

// ---------- split / merge ----------

#[test]
fn split_then_merge_round_trips_collateral() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&user, &2_000);
    assert_eq!(client.get_position(&user), (2_000, 2_000));
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&user), 3_000);

    client.merge(&user, &2_000);
    assert_eq!(client.get_position(&user), (0, 0));
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&user), 5_000);

    assert_solvent(&h);
}

#[test]
fn merge_more_than_held_rejected() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);
    assert_eq!(client.try_merge(&user, &2_000), Err(Ok(Error::InsufficientBalance)));
}

// ---------- pause / unpause ----------

#[test]
fn pause_blocks_buy_and_sell_but_not_split_merge_or_redeem() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.pause();
    assert!(client.is_paused());

    assert_eq!(
        client.try_buy(&user, &Prediction::Yes, &1_000, &0),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        client.try_sell(&user, &Prediction::Yes, &1_000, &0),
        Err(Ok(Error::Paused))
    );

    // split/merge are fixed 1:1, not AMM-priced — a pause meant to stop a
    // buggy AMM curve has no reason to also freeze these.
    client.split(&user, &1_000);
    client.merge(&user, &1_000);

    client.unpause();
    assert!(!client.is_paused());
    let total_yes = client.buy(&user, &Prediction::Yes, &1_000, &0);
    assert!(total_yes > 0);
}

#[test]
fn pause_requires_admin_auth() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.pause();
    // `mock_all_auths()` auto-approves every call regardless of caller, but
    // still records which address's `require_auth()` fired — confirming
    // it's the market's admin, not e.g. an arbitrary caller, is the
    // meaningful check here (catches a copy-paste bug like gating on
    // `user` instead of `m.admin`).
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, h.admin);
}

#[test]
fn set_fee_curve_rejects_any_increase_and_leaves_the_curve_untouched() {
    let h = setup(1_000_000, 10_000); // base=100, min=20
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    // Lowering both bounds is allowed, and requires the admin's auth.
    client.set_fee_curve(&80, &10);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, h.admin);
    let m = client.get_market();
    assert_eq!((m.base_fee_bps, m.min_fee_bps), (80, 10));
    assert_eq!(client.get_fee(), 80); // fresh market: fee == base

    // Raising either bound is rejected and leaves the curve where it was.
    assert_eq!(
        client.try_set_fee_curve(&90, &10),
        Err(Ok(Error::FeeIncreaseNotAllowed))
    );
    assert_eq!(
        client.try_set_fee_curve(&80, &15),
        Err(Ok(Error::FeeIncreaseNotAllowed))
    );
    // An inverted curve is InvalidFeeBps, checked before the increase rule.
    assert_eq!(client.try_set_fee_curve(&50, &60), Err(Ok(Error::InvalidFeeBps)));
    let m = client.get_market();
    assert_eq!((m.base_fee_bps, m.min_fee_bps), (80, 10));
    assert_eq!(client.get_fee(), 80);

    // Not `Open` any more: refused, no curve left to adjust.
    h.env.ledger().set_timestamp(h.expiry + h.grace + 1);
    client.cancel();
    assert_eq!(
        client.try_set_fee_curve(&40, &5),
        Err(Ok(Error::MarketSettledOrCancelled))
    );
}

/// Brute-forces the monotonicity argument in `set_fee_curve`'s doc comment
/// against the shared curve math: for every decrease-only change over a grid
/// of curves, the new fee never exceeds the old one at any `total_supply`.
/// `initial_liquidity` is odd so the floor division is actually exercised.
#[test]
fn a_decrease_only_change_never_charges_more_at_any_total_supply() {
    let initial_liquidity: i128 = 997;
    let bounds = [0u32, 1, 20, 100, 1000];
    let curves: std::vec::Vec<(u32, u32)> = bounds
        .iter()
        .flat_map(|&base| {
            bounds
                .iter()
                .filter(move |&&min| min <= base)
                .map(move |&min| (base, min))
        })
        .collect();

    for &(old_base, old_min) in &curves {
        for &(new_base, new_min) in curves.iter().filter(|(b, m)| *b <= old_base && *m <= old_min) {
            for total_supply in initial_liquidity..=initial_liquidity * 20 {
                let old = polaris_ctf_math::effective_fee_bps(old_base, old_min, initial_liquidity, total_supply);
                let new = polaris_ctf_math::effective_fee_bps(new_base, new_min, initial_liquidity, total_supply);
                assert!(
                    new <= old,
                    "({old_base},{old_min}) -> ({new_base},{new_min}) charged {new} > {old} at total_supply {total_supply}"
                );
            }
        }
    }
}

/// The function name of a recorded top-level auth node.
fn auth_fn_name(inv: &AuthorizedInvocation) -> Symbol {
    match &inv.function {
        AuthorizedFunction::Contract((_, name, _)) => name.clone(),
        other => panic!("expected a contract auth, got {other:?}"),
    }
}

/// Issue #107: `mock_all_auths()` auto-approves every address, so a
/// `require_auth()` on the *wrong* address (e.g. `treasury` instead of
/// `user`) would still pass every other test in this file. These assert the
/// exact `(address, invocation)` pair recorded by `env.auths()` for each
/// user-gated entrypoint, so deleting or mis-targeting any single
/// `require_auth` line breaks a test.
#[test]
fn split_requires_exactly_the_users_auth() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&user, &1_000);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, user);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("split"));
}

#[test]
fn merge_requires_exactly_the_users_auth() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    client.merge(&user, &1_000);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, user);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("merge"));
}

#[test]
fn buy_requires_exactly_the_users_auth() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.buy(&user, &Prediction::Yes, &1_000, &0);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, user);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("buy"));
}

#[test]
fn sell_requires_exactly_the_users_auth() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);

    client.sell(&user, &Prediction::Yes, &shares, &0);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, user);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("sell"));
}

#[test]
fn transfer_requires_exactly_the_senders_auth() {
    let h = setup(1_000_000, 10_000);
    let from = Address::generate(&h.env);
    let to = Address::generate(&h.env);
    fund(&h, &from, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&from, &1_000);

    client.transfer(&from, &to, &Prediction::Yes, &400);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, from);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("transfer"));
}

#[test]
fn redeem_requires_exactly_the_users_auth() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    h.env.ledger().set_timestamp(h.expiry + h.grace + 1);
    client.cancel();
    client.redeem(&user);
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, user);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("redeem"));
}

#[test]
fn unpause_requires_exactly_the_admins_auth() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.pause();

    client.unpause();
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, h.admin);
    assert_eq!(auth_fn_name(&auths[0].1), symbol_short!("unpause"));
}

#[test]
fn redeem_still_works_while_paused() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    client.pause();

    h.env.ledger().set_timestamp(h.expiry + h.grace + 1);
    client.cancel();
    // Cancelled payout is always callable, pause or not — funds already
    // resolved/cancelled must never be frozen by a trading-halt switch.
    let payout = client.redeem(&user);
    assert_eq!(payout, 1_000);
}

// ---------- buy / sell (AMM) ----------

#[test]
fn buy_yes_moves_price_up_and_costs_more_than_split_alone() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let total_yes = client.buy(&user, &Prediction::Yes, &1_000, &0);
    // buyer should receive MORE than 1,000 YES shares (bonus from the swap)
    assert!(total_yes > 1_000, "expected AMM bonus, got {total_yes}");
    assert_eq!(client.get_position(&user), (total_yes, 0));

    let (yes_bps, no_bps) = client.get_price();
    assert!(yes_bps > 5_000, "YES should now be more expensive: {yes_bps}");
    assert_eq!(yes_bps + no_bps, 10_000);

    assert_solvent(&h);
}

#[test]
fn buy_respects_slippage_floor() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let res = client.try_buy(&user, &Prediction::Yes, &1_000, &1_000_000_000);
    assert_eq!(res, Err(Ok(Error::SlippageExceeded)));
}

#[test]
fn buy_then_sell_returns_close_to_original_minus_fees() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    let collateral_back = client.sell(&user, &Prediction::Yes, &shares, &0);

    // round-trip with two fee/slippage-bearing trades must return strictly
    // less than staked, but shouldn't be devastating for a 10%-of-pool trade
    assert!(collateral_back < 1_000);
    assert!(collateral_back > 800, "got {collateral_back}");

    assert_solvent(&h);
}

#[test]
fn sell_full_one_sided_position_returns_nonzero_collateral() {
    // Regression: a naive "swap to opposite side then merge" sell returns
    // ZERO when the seller's entire prediction-side balance is swapped away
    // (they end up on the pure opposite side with nothing left to merge).
    // The closed-form FPMM sell must not have this failure mode.
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    assert_eq!(client.get_position(&user), (shares, 0)); // pure one-sided position

    let collateral_back = client.sell(&user, &Prediction::Yes, &shares, &0);
    assert!(collateral_back > 0, "sell of a full one-sided position returned zero");
    assert_eq!(client.get_position(&user), (0, 0));

    assert_solvent(&h);
}

#[test]
fn buy_return_equals_position_delta_on_bought_side() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let (yes_before, no_before) = client.get_position(&user);
    let returned = client.buy(&user, &Prediction::Yes, &1_000, &0);
    let (yes_after, no_after) = client.get_position(&user);

    assert_eq!(returned, yes_after - yes_before);
    assert_eq!(no_after, no_before);
    assert_solvent(&h);
}

#[test]
fn sell_return_equals_collateral_received() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let token = token::Client::new(&h.env, &h.token_id);

    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    let (yes_before, _) = client.get_position(&user);
    let balance_before = token.balance(&user);

    let returned = client.sell(&user, &Prediction::Yes, &shares, &0);
    let (yes_after, _) = client.get_position(&user);
    let balance_after = token.balance(&user);

    assert_eq!(returned, balance_after - balance_before);
    assert_eq!(returned, yes_before - yes_after);
    assert_solvent(&h);
}

#[test]
fn buy_after_expiry_rejected() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    h.env.ledger().set_timestamp(h.expiry);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let res = client.try_buy(&user, &Prediction::Yes, &1_000, &0);
    assert_eq!(res, Err(Ok(Error::MarketExpiredAwaitingSettlement)));
}

// ---------- preview_buy / preview_sell ----------

#[test]
fn preview_buy_matches_buy_and_changes_no_state() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let before = client.get_market();
    let preview = client.preview_buy(&Prediction::Yes, &1_000);
    assert_eq!(client.get_market(), before);
    assert_eq!(client.get_position(&user), (0, 0));

    let returned = client.buy(&user, &Prediction::Yes, &1_000, &0);
    assert_eq!(preview, returned);
    assert_solvent(&h);
}

#[test]
fn preview_sell_matches_sell_and_changes_no_state() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    let before = client.get_market();
    let preview = client.preview_sell(&Prediction::Yes, &shares);
    assert_eq!(client.get_market(), before);
    assert_eq!(client.get_position(&user), (shares, 0));

    let returned = client.sell(&user, &Prediction::Yes, &shares, &0);
    assert_eq!(preview, returned);
    assert_solvent(&h);
}

#[test]
fn preview_rejects_what_buy_and_sell_reject() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    assert_eq!(
        client.try_preview_buy(&Prediction::Yes, &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        client.try_preview_sell(&Prediction::Yes, &0),
        Err(Ok(Error::InvalidAmount))
    );

    let collateral = collateral_for_amount_out(&h, 10_000, 10_000, 5_000);
    assert_eq!(
        client.try_preview_buy(&Prediction::Yes, &collateral),
        Err(Ok(Error::PoolDepthExceeded))
    );

    client.pause();
    assert_eq!(client.try_preview_buy(&Prediction::Yes, &1_000), Err(Ok(Error::Paused)));
    assert_eq!(
        client.try_preview_sell(&Prediction::Yes, &1_000),
        Err(Ok(Error::Paused))
    );
    client.unpause();

    h.env.ledger().set_timestamp(h.expiry);
    assert_eq!(
        client.try_preview_buy(&Prediction::Yes, &1_000),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
    assert_eq!(
        client.try_preview_sell(&Prediction::Yes, &1_000),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
}

// ---------- transfer ----------

#[test]
fn transfer_moves_shares_between_addresses() {
    let h = setup(1_000_000, 10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    client.transfer(&alice, &bob, &Prediction::Yes, &400);

    assert_eq!(client.get_position(&alice), (600, 1_000));
    assert_eq!(client.get_position(&bob), (400, 0));
    assert_solvent(&h);
}

#[test]
fn transfer_insufficient_balance_rejected() {
    let h = setup(1_000_000, 10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let res = client.try_transfer(&alice, &bob, &Prediction::Yes, &1);
    assert_eq!(res, Err(Ok(Error::InsufficientBalance)));
}

#[test]
fn transfer_to_the_contract_itself_rejected() {
    let h = setup(1_000_000, 10_000);
    let alice = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    let res = client.try_transfer(&alice, &h.market_id, &Prediction::Yes, &400);
    assert_eq!(res, Err(Ok(Error::InvalidRecipient)));
    assert_eq!(client.get_position(&alice), (1_000, 1_000));
    assert_solvent(&h);
}

#[test]
fn transfer_to_self_is_a_noop() {
    let h = setup(1_000_000, 10_000);
    let alice = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    client.transfer(&alice, &alice, &Prediction::Yes, &400);
    assert_eq!(client.get_position(&alice), (1_000, 1_000));
    assert_solvent(&h);
}

#[test]
fn transfer_bumps_the_instance_ttl() {
    let h = setup(1_000_000, 10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    // Age the instance until its TTL is below the bump threshold, so a
    // transfer that failed to bump it would leave it below the threshold.
    let start = h.env.ledger().sequence();
    h.env.ledger().set_sequence_number(start + BUMP_TO - 1_000);
    client.transfer(&alice, &bob, &Prediction::Yes, &400);

    let ttl = h.env.storage().instance().get_ttl();
    assert!(ttl >= BUMP_THRESHOLD, "transfer must bump the instance TTL, got {ttl}");
}

// ---------- settle ----------

#[test]
fn settle_before_expiry_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let payload = build_payload(
        FEED_ID,
        60_000_00000000,
        -8,
        h.env.ledger().timestamp() as u64 * 1_000_000,
    );
    let bytes = Bytes::from_slice(&h.env, &payload);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::ExpiryNotReached)));
}

#[test]
fn settle_yes_wins_on_price_at_or_above_strike() {
    let h = setup(1_000_000, 10_000); // strike = $10,000.00
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);

    h.env.ledger().set_timestamp(h.expiry);
    // price exactly at strike: $10,000.00 == 1_000_000_000_00 * 10^-8
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000); // agrees with Lazer's $10,000.00
    client.settle(&bytes);

    let m = client.get_market();
    assert_eq!(m.status, MarketStatus::ResolvedYes); // inclusive >= rule
    assert_eq!(m.final_price, 1_000_000);

    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    let payout = client.redeem(&user);
    assert_eq!(payout, shares);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(after - before, shares);

    assert_solvent(&h);
}

#[test]
fn settle_no_wins_below_strike_and_yes_side_gets_nothing() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);

    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 9_999_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 999_900); // agrees with Lazer's $9,999.00
    client.settle(&bytes);

    let m = client.get_market();
    assert_eq!(m.status, MarketStatus::ResolvedNo);

    // Losing-only holder: one call clears the YES balance and pays nothing.
    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(client.redeem(&user), 0);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&user), before);
    assert_eq!(client.get_position(&user), (0, 0));
    let _ = shares;
    assert_solvent(&h);
    // A holder with no shares at all still gets NothingToRedeem.
    assert_eq!(client.try_redeem(&user), Err(Ok(Error::NothingToRedeem)));
    assert_solvent(&h);
}

#[test]
fn settle_rejects_stale_price() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let stale_ts = (h.expiry - 1_000) * 1_000_000; // > 5 min before expiry
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, stale_ts);
    let bytes = Bytes::from_slice(&h.env, &payload);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::StalePrice)));
}

#[test]
fn settle_accepts_a_print_exactly_at_expiry() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry + 400);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle(&bytes);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
    assert_solvent(&h);
}

#[test]
fn settle_rejects_a_print_one_second_after_expiry_even_within_the_freshness_window() {
    // The caller picks the payload, so a print after expiry (here 1s after,
    // well inside PRICE_FRESHNESS_WINDOW_SECS) must not be usable.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry + 400);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, (h.expiry + 1) * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    assert_eq!(client.try_preview_settlement(&bytes), Err(Ok(Error::FuturePrice)));
    assert_eq!(client.try_settle(&bytes), Err(Ok(Error::FuturePrice)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_accepts_fresh_payload_level_timestamp_when_feed_omits_its_own() {
    // Fallback branch: the feed carries no `feed_update_timestamp`, so
    // `settle` must trust the payload-level `verified.timestamp` instead.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload_with_feed_ts(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000, None);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle(&bytes);

    let m = client.get_market();
    assert_eq!(m.status, MarketStatus::ResolvedYes);
    assert_eq!(m.final_price, 1_000_000);
    assert_solvent(&h);
}

#[test]
fn settle_rejects_stale_payload_level_timestamp_when_feed_omits_its_own() {
    // Same fallback branch, stale outcome: the payload-level timestamp is
    // what gets freshness-checked, so an old one must reject.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let stale_ts = (h.expiry - 1_000) * 1_000_000; // > 5 min before expiry
    let payload = build_payload_with_feed_ts(FEED_ID, 10_000_00000000, -8, stale_ts, None);
    let bytes = Bytes::from_slice(&h.env, &payload);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::StalePrice)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_rejects_wrong_feed_id() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID + 1, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::FeedNotFound)));
}

#[test]
fn double_settle_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle(&bytes);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::AlreadyFinalized)));
}

// ---------- emitted events ----------
//
// Every event-emitting entrypoint gets one test asserting the exact
// `(topics, data)` pair it publishes, so an accidental topic rename or
// payload-shape change fails here instead of silently breaking an indexer.
// Downstream consumers per event:
//   init    -> deployment tooling / market directory indexers (strike, expiry)
//   paused  -> trading UIs + keeper bots that stop quoting on a halt
//   unpaused-> same, resuming quotes
//   split   -> position indexers (per-user YES/NO balances)
//   merge   -> position indexers
//   buy     -> price/volume indexers, portfolio trackers, AMM analytics
//   sell    -> price/volume indexers, portfolio trackers, AMM analytics
//   xfer    -> position indexers / transfer feeds
//   settle  -> settlement watchers, redemption UIs, oracle-consumed feeds
//   cancel  -> settlement watchers, redemption UIs
//   redeem  -> payout ledgers, treasury accounting

/// Asserts the last emitted event is exactly `(topics, data)`, comparing
/// the XDR `ScVal` forms so the assertion is on the wire shape an indexer
/// actually sees, not on Rust-side equality of the source values.
fn assert_last_event<T, D>(h: &Harness, topics: T, data: D)
where
    T: IntoVal<Env, soroban_sdk::Vec<soroban_sdk::Val>>,
    D: IntoVal<Env, soroban_sdk::Val>,
{
    use soroban_sdk::xdr::{ContractEventBody, ScVal, ScVec};
    let all = h.env.events().all();
    let last = all.events().last().expect("no events emitted");
    let ContractEventBody::V0(body) = &last.body;
    let want_topics = ScVal::try_from_val(&h.env, &topics.into_val(&h.env)).unwrap();
    let want_data = ScVal::try_from_val(&h.env, &data.into_val(&h.env)).unwrap();
    assert_eq!(ScVal::Vec(Some(ScVec(body.topics.clone()))), want_topics, "event topics mismatch");
    assert_eq!(body.data, want_data, "event data mismatch");
}

/// The data `Val` of the most recent event, for decoding it into a typed tuple.
fn last_event_data(env: &Env) -> Val {
    use soroban_sdk::xdr::ContractEventBody;
    let all = env.events().all();
    let last = all.events().last().expect("no events emitted");
    let ContractEventBody::V0(body) = &last.body;
    Val::try_from_val(env, &body.data).unwrap()
}

#[test]
fn init_emits_strike_and_expiry() {
    let h = setup(1_000_000, 10_000);
    assert_last_event(&h, (symbol_short!("init"),), (1_000_000i128, h.expiry));
}

#[test]
fn pause_and_unpause_emit_events() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.pause();
    assert_last_event(&h, (symbol_short!("paused"),), ());
    client.unpause();
    assert_last_event(&h, (symbol_short!("unpaused"),), ());
}

#[test]
fn split_and_merge_emit_events() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&user, &2_000);
    assert_last_event(&h, (symbol_short!("split"), user.clone()), 2_000i128);

    client.merge(&user, &2_000);
    assert_last_event(&h, (symbol_short!("merge"), user.clone()), 2_000i128);
}

#[test]
fn buy_emits_collateral_and_shares_out() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let total_yes = client.buy(&user, &Prediction::Yes, &1_000, &0);
    assert_last_event(
        &h,
        (symbol_short!("buy"), user.clone(), Prediction::Yes),
        (1_000i128, total_yes - 1_000),
    );
}

#[test]
fn sell_emits_shares_in_and_collateral_out() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    let collateral_back = client.sell(&user, &Prediction::Yes, &shares, &0);
    assert_last_event(
        &h,
        (symbol_short!("sell"), user.clone(), Prediction::Yes),
        (shares, collateral_back),
    );
}

#[test]
fn transfer_emits_xfer_event() {
    let h = setup(1_000_000, 10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    client.transfer(&alice, &bob, &Prediction::Yes, &400);
    assert_last_event(
        &h,
        (symbol_short!("xfer"), alice.clone(), bob.clone(), Prediction::Yes),
        400i128,
    );
}

#[test]
fn settle_emits_status_and_final_price() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    let before = client.get_market();
    client.settle(&bytes);

    assert_last_event(
        &h,
        (symbol_short!("settle"),),
        (
            MarketStatus::ResolvedYes,
            1_000_000i128,
            SettlementSource::Lazer,
            h.expiry,
            before.treasury,
            before.pool_yes,
            before.pool_no,
        ),
    );
}

#[test]
fn cancel_emits_event() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry + h.grace + 1);
    let before = client.get_market();
    client.cancel();
    assert_last_event(
        &h,
        (symbol_short!("cancel"),),
        (before.treasury, before.pool_yes, before.pool_no),
    );
}

#[test]
fn redeem_emits_payout() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    h.env.ledger().set_timestamp(h.expiry + h.grace + 1);
    client.cancel();
    let payout = client.redeem(&user);
    assert_last_event(&h, (symbol_short!("redeem"), user.clone()), payout);
}

// ---------- on-chain Reflector cross-check ----------

#[test]
fn settle_rejects_when_reflector_has_no_price_yet() {
    // Fails closed, not gracefully-degrades — the whole point of moving
    // this on-chain (see the module doc's "why fail closed" section). Mock
    // Reflector starts with no price set at all (`lastprice` returns
    // `None`), same as a fresh/never-updated real oracle instance would.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::ReflectorPriceUnavailable)));
    assert_eq!(
        client.get_market().status,
        MarketStatus::Open,
        "a failed cross-check must not finalize the market"
    );
}

#[test]
fn settle_rejects_a_stale_reflector_price() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);

    let stale_ts = h.expiry - REFLECTOR_MAX_STALENESS_SECS - 1;
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_price(
        &default_reflector_config(&h.env, &h.reflector_id).asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &stale_ts,
    );

    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::ReflectorPriceStale)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_rejects_on_gross_lazer_reflector_divergence_and_is_not_stranded() {
    // This is the whole point of the feature: a Lazer payload that, before
    // this change, would have settled the market successfully (see
    // `settle_yes_wins_on_price_at_or_above_strike`, identical inputs)
    // instead gets rejected once a genuinely independent second oracle
    // disagrees with it. Then proves the rejection didn't strand
    // anything — correcting the mock price and re-calling `settle`
    // succeeds normally, same as it always would have.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000); // Lazer: $10,000.00
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 2_000_000); // Reflector: $20,000.00 — 100% apart, way past 150bps
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::OracleDivergence)));
    assert_eq!(
        client.get_market().status,
        MarketStatus::Open,
        "a divergence rejection must not finalize the market"
    );

    set_reflector_price_cents(&h, 1_000_000); // corrected to agree
    client.settle(&bytes);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
}

#[test]
fn settle_accepts_a_small_divergence_within_tolerance() {
    // 150bps = 1.5% default tolerance — a real but small cross-path
    // discrepancy (the two oracles' own aggregation/latency differences,
    // not a data error) must not block a healthy settlement.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000); // $10,000.00
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 1_001_000); // $10,010.00 — 100bps apart, under the 150bps default
    client.settle(&bytes);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
}

// ---------- settle_via_reflector: Lazer-free settlement ----------
//
// Added when Pyth Lazer's public access moved behind a paid subscription —
// Reflector was already a trusted, free, on-chain, no-API-key dependency
// (it's required every real settle() call already corroborates against),
// so this promotes it from corroborator to primary reference price for
// deployments that can't or won't pay for Lazer access. Same preconditions,
// same fail-closed discipline, same payout mechanics as `settle` — these
// tests mirror the Lazer-path tests above one-for-one.

#[test]
fn settle_via_reflector_yes_wins_on_price_at_or_above_strike() {
    let h = setup(1_000_000, 10_000); // strike = $10,000.00
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);

    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000); // exactly at strike
    client.settle_via_reflector();

    let m = client.get_market();
    assert_eq!(m.status, MarketStatus::ResolvedYes); // inclusive >= rule, same as settle()
    assert_eq!(m.final_price, 1_000_000);

    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    let payout = client.redeem(&user);
    assert_eq!(payout, shares);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(after - before, shares);

    assert_solvent(&h);
}

#[test]
fn settle_via_reflector_no_wins_below_strike() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 999_900); // $9,999.00
    client.settle_via_reflector();
    assert_eq!(client.get_market().status, MarketStatus::ResolvedNo);
    assert_solvent(&h);
}

// ---------- preview_settlement: read-only what-if ----------

#[test]
fn preview_settlement_matches_settle_and_changes_nothing() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);

    let before = client.get_market();
    let unchanged = (before.status, before.final_price, before.pool_yes, before.pool_no);
    let preview = client.preview_settlement(&bytes);
    assert_eq!(
        preview,
        SettlementPreview {
            final_price: 1_000_000,
            outcome: MarketStatus::ResolvedYes,
        }
    );
    // Zero state change: still open, untouched price/pools.
    let after_preview = client.get_market();
    assert_eq!(
        (
            after_preview.status,
            after_preview.final_price,
            after_preview.pool_yes,
            after_preview.pool_no
        ),
        unchanged
    );

    client.settle(&bytes);
    let after = client.get_market();
    assert_eq!(after.status, preview.outcome);
    assert_eq!(after.final_price, preview.final_price);
}

#[test]
fn preview_settlement_via_reflector_matches_settle_via_reflector() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 999_900);

    let before = client.get_market();
    let unchanged = (before.status, before.final_price, before.pool_yes, before.pool_no);
    let preview = client.preview_settlement_via_reflector();
    assert_eq!(
        preview,
        SettlementPreview {
            final_price: 999_900,
            outcome: MarketStatus::ResolvedNo,
        }
    );
    let after_preview = client.get_market();
    assert_eq!(
        (
            after_preview.status,
            after_preview.final_price,
            after_preview.pool_yes,
            after_preview.pool_no
        ),
        unchanged
    );

    client.settle_via_reflector();
    assert_eq!(client.get_market().status, preview.outcome);
}

#[test]
fn preview_settlement_reports_why_it_cannot_resolve_yet() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let payload = build_payload(
        FEED_ID,
        10_000_00000000,
        -8,
        h.env.ledger().timestamp() as u64 * 1_000_000,
    );
    let bytes = Bytes::from_slice(&h.env, &payload);

    // Before expiry, the same error settle() would return.
    assert_eq!(client.try_preview_settlement(&bytes), Err(Ok(Error::ExpiryNotReached)));
    assert_eq!(
        client.try_preview_settlement_via_reflector(),
        Err(Ok(Error::ExpiryNotReached))
    );

    h.env.ledger().set_timestamp(h.expiry);
    // Reflector has no print at the boundary yet — fails closed exactly as settle would.
    assert_eq!(
        client.try_preview_settlement_via_reflector(),
        Err(Ok(Error::StalePrice))
    );
}

/// The `settle` event's third data field is the path discriminator, so an
/// indexer can tell the two settlement paths apart from the event alone.
#[test]
fn settle_event_records_settlement_source() {
    use soroban_sdk::testutils::Events as _;
    use soroban_sdk::TryFromVal;

    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);

    // Lazer path.
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    let pre = client.get_market(); // pools are zeroed by settlement, so capture the sweep first
    client.settle(&bytes);

    let data = last_event_data(&h.env);
    let (status, cents, source, price_ts, treasury, swept_yes, swept_no) =
        <(MarketStatus, i128, SettlementSource, u64, Address, i128, i128)>::try_from_val(&h.env, &data).unwrap();
    assert_eq!(status, MarketStatus::ResolvedYes);
    assert_eq!(cents, 1_000_000);
    assert_eq!(source, SettlementSource::Lazer);
    assert_eq!(price_ts, h.expiry); // the Lazer feed timestamp (µs → s) in the payload
    assert_eq!(treasury, pre.treasury);
    assert_eq!(swept_yes, pre.pool_yes);
    assert_eq!(swept_no, pre.pool_no);

    // Reflector path, on a fresh market.
    let h2 = setup(1_000_000, 10_000);
    let client2 = PolarisMarketClient::new(&h2.env, &h2.market_id);
    h2.env.ledger().set_timestamp(h2.expiry);
    set_reflector_price_cents(&h2, 1_000_000);
    let pre2 = client2.get_market();
    client2.settle_via_reflector();

    let data2 = last_event_data(&h2.env);
    let (status2, cents2, source2, price_ts2, treasury2, swept_yes2, swept_no2) =
        <(MarketStatus, i128, SettlementSource, u64, Address, i128, i128)>::try_from_val(&h2.env, &data2).unwrap();
    assert_eq!(status2, MarketStatus::ResolvedYes);
    assert_eq!(cents2, 1_000_000);
    assert_eq!(source2, SettlementSource::Reflector);
    assert_eq!(treasury2, pre2.treasury);
    assert_eq!(swept_yes2, pre2.pool_yes);
    assert_eq!(swept_no2, pre2.pool_no);
    assert_eq!(price_ts2, h2.expiry); // the Reflector print's timestamp (mock sets it to ledger time)
    assert_ne!(source, source2);
}

#[test]
fn settle_via_reflector_rejects_before_expiry() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    set_reflector_price_cents(&h, 1_000_000);
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::ExpiryNotReached)));
}

#[test]
fn settle_via_reflector_rejects_when_reflector_has_no_price_yet() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::StalePrice)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_via_reflector_rejects_a_stale_price() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let stale_ts = h.expiry - REFLECTOR_MAX_STALENESS_SECS - 1;
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_price(
        &default_reflector_config(&h.env, &h.reflector_id).asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &stale_ts,
    );
    // Only the print at the resolution boundary is read, so an old print
    // elsewhere reads as "no price in the window" rather than a stale one.
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::StalePrice)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_via_reflector_does_not_overflow_on_a_u64_max_adjacent_timestamp() {
    // A print far in the future is never read: the market asks for the
    // boundary at or before expiry, and this one is not there, so it fails
    // closed as stale instead of tripping over the future timestamp.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_price(
        &default_reflector_config(&h.env, &h.reflector_id).asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &(u64::MAX - 1),
    );
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::StalePrice)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_via_reflector_rejects_a_price_that_predates_expiry_by_more_than_the_freshness_window() {
    // Distinct from plain staleness: a price timestamped just outside
    // PRICE_FRESHNESS_WINDOW_SECS *before expiry* is still well within
    // max_staleness_secs of `now` (expiry itself, here) — this must still
    // reject, the same freshness-near-expiry bound the Lazer path enforces.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let old_ts = h.expiry - PRICE_FRESHNESS_WINDOW_SECS - 1;
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_price(
        &default_reflector_config(&h.env, &h.reflector_id).asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &old_ts,
    );
    h.env.ledger().set_timestamp(h.expiry);
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::StalePrice)));
}

#[test]
fn settle_via_reflector_settles_on_the_boundary_print_even_after_later_prints_land() {
    // Regression for the one-tick settlement window: Reflector keeps
    // publishing after expiry, so `lastprice` is soon newer than expiry.
    // The market must still settle on the last print at or before expiry,
    // and must ignore the later print — here one that would flip the outcome.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let res = REFLECTOR_RESOLUTION_SECS as u64;
    let boundary = h.expiry - h.expiry % res;
    assert_eq!(
        boundary,
        h.expiry - 100,
        "harness expiry sits 100s past a resolution boundary"
    );
    let asset = default_reflector_config(&h.env, &h.reflector_id).asset;
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_price(&asset, &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)), &boundary);
    reflector_client.set_price(
        &asset,
        &(999_900i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &(h.expiry + 200),
    );

    h.env.ledger().set_timestamp(h.expiry + 400);
    client.settle_via_reflector();
    let m = client.get_market();
    assert_eq!(m.status, MarketStatus::ResolvedYes);
    assert_eq!(m.final_price, 1_000_000);
    assert_solvent(&h);
}

#[test]
fn settle_via_reflector_rejects_when_only_an_older_non_boundary_print_exists() {
    // A print that is not at the last resolution boundary is not the
    // settlement price, however close to expiry it sits.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let asset = default_reflector_config(&h.env, &h.reflector_id).asset;
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_price(
        &asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &(h.expiry - 400),
    );
    reflector_client.set_price(
        &asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &(h.expiry + 200),
    );
    h.env.ledger().set_timestamp(h.expiry + 400);
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::StalePrice)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

#[test]
fn settle_via_reflector_rejects_decimals_drift_since_initialize() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    reflector_client.set_decimals(&(REFLECTOR_DECIMALS + 1));
    reflector_client.set_price(
        &default_reflector_config(&h.env, &h.reflector_id).asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &last_reflector_boundary(&h),
    );
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::ReflectorDecimalsDriftedSinceInit)));
}

#[test]
fn double_settle_via_reflector_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle_via_reflector();
    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::AlreadyFinalized)));
}

#[test]
fn settle_via_reflector_and_settle_are_mutually_exclusive_once_one_finalizes() {
    // Whichever path finalizes first wins — the other path must then see
    // an already-finalized market, not a second, conflicting resolution.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle_via_reflector();

    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::AlreadyFinalized)));
}

#[test]
fn settle_via_reflector_still_requires_redstone_agreement_when_configured() {
    // Unanimous, not "Reflector alone is always enough once promoted to
    // primary" — mirrors settle()'s own RedStone unanimity requirement.
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000); // $10,000.00
    set_redstone_price_cents(&h.env, &redstone_id, 2_000_000); // $20,000.00 — gross divergence

    let res = client.try_settle_via_reflector();
    assert_eq!(res, Err(Ok(Error::OracleDivergence)));
    assert_eq!(client.get_market().status, MarketStatus::Open);

    set_redstone_price_cents(&h.env, &redstone_id, 1_000_000); // corrected to agree
    client.settle_via_reflector();
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
}

// ---------- CPU/memory budget regression (all three oracle legs) ----------
//
// Both settlement paths read all three oracle legs (Lazer payload, Reflector,
// RedStone). These tests pin their measured cost below a recorded ceiling so
// a future change can't quietly push settlement toward the network's
// per-transaction limits. Numbers and limits are recorded in the README.

/// 70% of Stellar mainnet's per-transaction limits (100M CPU instructions,
/// 40MB memory) — see the README's "CPU & memory budget" section.
const CPU_BUDGET_LIMIT: u64 = 70_000_000;
const MEM_BUDGET_LIMIT: u64 = 28_000_000;

fn assert_within_budget(env: &Env, label: &str) {
    let budget = env.cost_estimate().budget();
    let cpu = budget.cpu_instruction_cost();
    let mem = budget.memory_bytes_cost();
    std::println!("{label}: cpu={cpu} mem={mem}");
    assert!(cpu < CPU_BUDGET_LIMIT, "{label} CPU {cpu} exceeds {CPU_BUDGET_LIMIT}");
    assert!(
        mem < MEM_BUDGET_LIMIT,
        "{label} memory {mem} exceeds {MEM_BUDGET_LIMIT}"
    );
}

#[test]
fn settle_with_all_three_oracle_legs_stays_within_budget() {
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    set_redstone_price_cents(&h.env, &redstone_id, 1_000_000);

    h.env.cost_estimate().budget().reset_unlimited();
    client.settle(&bytes);
    assert_within_budget(&h.env, "market::settle");

    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
    assert_solvent(&h);
}

#[test]
fn settle_via_reflector_with_all_three_oracle_legs_stays_within_budget() {
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000);
    set_redstone_price_cents(&h.env, &redstone_id, 1_000_000);

    h.env.cost_estimate().budget().reset_unlimited();
    client.settle_via_reflector();
    assert_within_budget(&h.env, "market::settle_via_reflector");

    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
    assert_solvent(&h);
}

// ---------- on-chain RedStone cross-check (optional third leg) ----------

#[test]
fn market_with_no_redstone_leg_settles_exactly_as_before() {
    // The regression bar this whole feature is built around: `setup` (no
    // RedStone configured) must remain byte-identical to every one of the
    // 32 pre-existing tests above — already proven by this file's full
    // suite passing unmodified, but stated as its own explicit test too:
    // `get_redstone_oracle` must read back `None`, and settlement must
    // succeed on Reflector agreement alone, same as always.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    assert_eq!(client.get_redstone_oracle(), None);

    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle(&bytes);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
}

#[test]
fn settle_succeeds_when_lazer_reflector_and_redstone_all_agree() {
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000); // $10,000.00
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 1_000_000);
    set_redstone_price_cents(&h.env, &redstone_id, 1_000_000);
    client.settle(&bytes);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
}

#[test]
fn settle_rejects_on_redstone_divergence_even_when_reflector_agrees() {
    // Unanimous, not majority: two-of-three agreeing (Lazer + Reflector)
    // is not enough once a RedStone leg is configured — the whole point
    // of adding a genuine third source rather than a looser quorum (see
    // this repo's README for the UMA precedent this design deliberately
    // avoids).
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000); // $10,000.00
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 1_000_000); // agrees with Lazer
    set_redstone_price_cents(&h.env, &redstone_id, 2_000_000); // $20,000.00 — way past 150bps
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::OracleDivergence)));
    assert_eq!(
        client.get_market().status,
        MarketStatus::Open,
        "a divergence rejection must not finalize the market"
    );

    set_redstone_price_cents(&h.env, &redstone_id, 1_000_000); // corrected to agree
    client.settle(&bytes);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);
}

#[test]
fn settle_rejects_when_redstone_has_no_price_yet() {
    let (h, _redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 1_000_000); // Reflector agrees; RedStone never set
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::RedstonePriceUnavailable)));
}

#[test]
fn settle_rejects_a_stale_redstone_price() {
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 1_000_000);
    let stale_ts = h.expiry - REFLECTOR_MAX_STALENESS_SECS - 1;
    let redstone_client = mock_sep40::MockSep40Client::new(&h.env, &redstone_id);
    redstone_client.set_price(
        &default_redstone_config(&h.env, &redstone_id).asset,
        &(1_000_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &stale_ts,
    );

    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::RedstonePriceStale)));
}

#[test]
fn settle_rejects_when_redstones_decimals_drift_from_what_was_pinned_at_init() {
    // The concrete landmine this design closes: RedStone's real Stellar
    // SEP-40 wrapper documents, on-chain, that its `decimals()` returns
    // the maximum precision across *every* asset it has registered, and
    // can change if a higher-precision feed is added later (confirmed
    // live against the real contract — see this repo's README). A naive
    // "trust whatever decimals() returns right now" implementation would
    // silently misinterpret RedStone's raw price the moment that changes.
    // Pinning `decimals_at_init` and re-checking it on every `settle()`
    // call turns that into this safe, detected rejection instead.
    let (h, redstone_id) = setup_with_redstone(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);

    set_reflector_price_cents(&h, 1_000_000);
    set_redstone_price_cents(&h.env, &redstone_id, 1_000_000);
    // Simulate RedStone's own admin registering a higher-precision feed on
    // the same wrapper contract after this market's `initialize()` pinned
    // `decimals_at_init` — nothing this contract did caused this.
    mock_sep40::MockSep40Client::new(&h.env, &redstone_id).set_decimals(&(REFLECTOR_DECIMALS + 4));

    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::RedstoneDecimalsDriftedSinceInit)));
    assert_eq!(client.get_market().status, MarketStatus::Open);
}

// ---------- cancel (liveness backstop) ----------

#[test]
fn cancel_before_grace_elapsed_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    let res = client.try_cancel();
    assert_eq!(res, Err(Ok(Error::GracePeriodNotElapsed)));
}

// ---------- settle-vs-cancel exactly at expiry + grace_period ----------
//
// `cancel` gates on `now < expiry + grace_period` and `settle` gates on
// `now < expiry`, so at the exact boundary ledger timestamp
// `expiry + grace_period` both are legal on an un-settled Open market.
// Whichever runs first wins; the other must then see `AlreadyFinalized`.
// Both orderings are pinned here, with exact timestamps.

/// A Lazer payload + agreeing Reflector price that `settle` accepts at
/// `expiry + grace_period` (feed timestamp == expiry, inside the freshness
/// window, price above strike so YES wins).
fn settle_at_boundary(h: &Harness, client: &PolarisMarketClient) {
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(h, 1_000_000); // agrees with Lazer's $10,000.00
    client.settle(&bytes);
}

#[test]
fn cancel_succeeds_at_exact_expiry_plus_grace_boundary() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    h.env.ledger().set_timestamp(h.expiry + h.grace);
    assert_eq!(client.get_market().status, MarketStatus::Open);

    client.cancel();
    assert_eq!(client.get_market().status, MarketStatus::Cancelled);
    assert_eq!(client.redeem(&user), 1_000);
    assert_solvent(&h);
}

#[test]
fn settle_first_at_boundary_then_cancel_is_already_finalized() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);

    h.env.ledger().set_timestamp(h.expiry + h.grace);
    settle_at_boundary(&h, &client);
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);

    let res = client.try_cancel();
    assert_eq!(res, Err(Ok(Error::AlreadyFinalized)));
    assert_eq!(client.get_market().status, MarketStatus::ResolvedYes);

    assert_eq!(client.redeem(&user), shares);
    assert_solvent(&h);
}

#[test]
fn cancel_first_at_boundary_then_settle_is_already_finalized() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    h.env.ledger().set_timestamp(h.expiry + h.grace);
    client.cancel();
    assert_eq!(client.get_market().status, MarketStatus::Cancelled);

    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    let bytes = Bytes::from_slice(&h.env, &payload);
    set_reflector_price_cents(&h, 1_000_000);
    let res = client.try_settle(&bytes);
    assert_eq!(res, Err(Ok(Error::AlreadyFinalized)));
    assert_eq!(client.get_market().status, MarketStatus::Cancelled);

    assert_eq!(client.redeem(&user), 1_000);
    assert_solvent(&h);
}

#[test]
fn cancel_after_grace_refunds_a_matched_pair_at_merge_parity() {
    // A matched pair (equal YES+NO from a plain split, no AMM involved) is
    // worth exactly what merge() would return for burning it together — one
    // unit of collateral per unit locked, not two. Paying `by + bn` here
    // (the pre-fix behavior) double-paid this exact case: 2_000 back for
    // 1_000 actually locked. See `cancel_redeem_stays_solvent_for_every_
    // holder_including_treasury` for why that matters beyond just this one
    // user overpaying — it can insolvency-lock whoever redeems next.
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000); // simplest case: matched pair, no swap

    h.env.ledger().set_timestamp(h.expiry + h.grace);
    client.cancel();

    let m = client.get_market();
    assert_eq!(m.status, MarketStatus::Cancelled);

    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    let payout = client.redeem(&user);
    assert_eq!(payout, 1_000); // (1000 YES + 1000 NO) / 2 — matches merge()'s value for the same holding
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(after - before, 1_000);

    assert_solvent(&h);
}

#[test]
fn init_rejects_oversize_expiry_and_grace_period() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = register_lazer(&env);
    let reflector_id = register_sep40(&env);
    let reflector_config = default_reflector_config(&env, &reflector_id);
    let expiry = env.ledger().timestamp() + DAY;

    // `expiry + grace_period` must never be able to overflow u64.
    let bad_expiry = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_expiry);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &u64::MAX,
            &3600u64,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidExpiry))
    );

    let bad_grace = env.register(PolarisMarket, ());
    let c = PolarisMarketClient::new(&env, &bad_grace);
    assert_eq!(
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &u64::MAX,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None
        ),
        Err(Ok(Error::InvalidGracePeriod))
    );
}

#[test]
fn init_enforces_expiry_horizon_and_grace_period_product_limits() {
    let env = Env::default();
    env.mock_all_auths();
    let now = 1_000_000u64;
    env.ledger().set_timestamp(now);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = env.register(mock_lazer::MockLazer, ());
    let reflector_id = env.register(mock_sep40::MockSep40, ());
    let reflector_config = default_reflector_config(&env, &reflector_id);
    let fresh = || PolarisMarketClient::new(&env, &env.register(PolarisMarket, ()));
    let init = |c: &PolarisMarketClient, expiry: u64, grace: u64| {
        c.try_initialize(
            &admin,
            &token_id,
            &6_000_000i128,
            &expiry,
            &grace,
            &lazer_id,
            &FEED_ID,
            &100u32,
            &20u32,
            &treasury,
            &1000i128,
            &reflector_config,
            &None,
        )
    };
    let at_limit_expiry = now + MAX_EXPIRY_HORIZON_SECS;
    let at_limit_grace = MAX_GRACE_PERIOD_SECS;

    // expiry: exactly at the 2-year horizon is accepted, one second past is not.
    assert!(
        init(&fresh(), at_limit_expiry, 3600).is_ok(),
        "expiry at the horizon is allowed"
    );
    assert_eq!(
        init(&fresh(), at_limit_expiry + 1, 3600),
        Err(Ok(Error::InvalidExpiry)),
        "expiry one second past the horizon is rejected"
    );

    // grace period: exactly 30 days is accepted, one second past is not.
    assert!(
        init(&fresh(), now + DAY, at_limit_grace).is_ok(),
        "grace at the limit is allowed"
    );
    assert_eq!(
        init(&fresh(), now + DAY, at_limit_grace + 1),
        Err(Ok(Error::InvalidGracePeriod)),
        "grace one second past the limit is rejected"
    );
}

#[test]
fn cancel_works_at_maximum_allowed_expiry_and_grace() {
    // The permissionless backstop must still fire for a market initialized
    // at the largest bounds `initialize` accepts.
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = register_lazer(&env);
    let reflector_id = register_sep40(&env);
    let market_id = env.register(PolarisMarket, ());
    let client = PolarisMarketClient::new(&env, &market_id);

    let expiry = env.ledger().timestamp() + MAX_EXPIRY_HORIZON_SECS;
    let grace = MAX_GRACE_PERIOD_SECS;
    client.initialize(
        &admin,
        &token_id,
        &6_000_000i128,
        &expiry,
        &grace,
        &lazer_id,
        &FEED_ID,
        &100u32,
        &20u32,
        &treasury,
        &1_000i128,
        &default_reflector_config(&env, &reflector_id),
        &None,
    );

    env.ledger().set_timestamp(expiry + grace - 1);
    assert_eq!(client.try_cancel(), Err(Ok(Error::GracePeriodNotElapsed)));

    env.ledger().set_timestamp(expiry + grace);
    client.cancel();
    assert_eq!(client.get_market().status, MarketStatus::Cancelled);
}

#[test]
fn cancel_refunds_directional_bettor_half_value_no_counterparty_needed() {
    // The scenario the original parimutuel design special-cased ("empty
    // winning pool"): a single bettor takes a directional position and the
    // oracle never resolves. Because they're actually holding a CTF share
    // backed by locked collateral (not a parimutuel claim on a shared
    // pool), a refund falls out of `cancel` + `redeem` with no special
    // casing at all — but only ever half the shares' face value, same as
    // any other holder: a voided market pays each complementary token 0.5,
    // the standard CTF answer (Polymarket, Gnosis) for exactly this reason
    // — it's the only per-holder formula that's solvent for every possible
    // holder no matter their trading history, without tracking anything new.
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);

    h.env.ledger().set_timestamp(h.expiry + h.grace);
    client.cancel();
    let payout = client.redeem(&user);
    assert_eq!(payout, shares / 2);

    assert_solvent(&h);
}

// ---------- fee bounded ----------

#[test]
fn fee_only_taken_on_swaps_never_on_split_merge_or_cancel() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    client.split(&user, &1_000);
    client.merge(&user, &1_000);
    // split+merge round-trip returns exactly what was put in, no fee skimmed
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&user), 5_000);
    assert_solvent(&h);
}

// ---------- fee curve ----------

#[test]
fn fee_starts_at_base_and_decays_toward_min_as_volume_grows() {
    let h = setup(1_000_000, 10_000); // base=100 (1%), min=20 (0.2%), seeded at 10_000
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000);

    // Fresh market: total_supply == initial_liquidity, fee == base exactly.
    assert_eq!(client.get_fee(), 100);

    // Split alone grows total_supply without any swap — enough on its own
    // to move the curve, independent of buy/sell behavior.
    client.split(&user, &10_000); // total_supply: 10_000 -> 20_000, doubled
    assert_eq!(client.get_fee(), 60); // 20 + (100-20)*10_000/20_000 = 20+40 = 60

    client.split(&user, &30_000); // total_supply: 20_000 -> 50_000 (5x seed)
    assert_eq!(client.get_fee(), 36); // 20 + 80*10_000/50_000 = 20+16 = 36

    // As total_supply grows without bound, fee strictly decreases and never
    // drops below min_fee_bps.
    client.split(&user, &950_000); // total_supply: 50_000 -> 1_000_000 (100x seed)
    let fee_at_100x = client.get_fee();
    assert!(fee_at_100x < 36 && fee_at_100x >= 20, "got {fee_at_100x}");

    assert_solvent(&h);
}

#[test]
fn fee_never_exceeds_base_even_if_total_supply_dips_back_toward_seed() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 100_000);

    client.split(&user, &40_000); // total_supply: 10_000 -> 50_000, fee compresses
    assert!(client.get_fee() < 100);

    client.merge(&user, &40_000); // back down to exactly initial_liquidity
    assert_eq!(client.get_fee(), 100); // curve is a pure function of current total_supply, not a ratchet

    assert_solvent(&h);
}

#[test]
fn flat_fee_curve_keeps_fee_constant_across_volume_growth() {
    // min == base is a legal config: the (base - min) == 0 arm of the curve.
    let h = setup_with_fees(1_000_000, 10_000, 50, 50);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000);

    assert_eq!(client.get_fee(), 50);
    client.split(&user, &10_000); // total_supply: 10_000 -> 20_000
    assert_eq!(client.get_fee(), 50);
    client.split(&user, &30_000); // total_supply: 20_000 -> 50_000
    assert_eq!(client.get_fee(), 50);
    client.split(&user, &950_000); // total_supply: 50_000 -> 1_000_000
    assert_eq!(client.get_fee(), 50);

    assert_solvent(&h);
}

#[test]
fn zero_fee_config_charges_nothing_and_round_trip_loses_only_slippage() {
    // base == 0 forces min == 0: the all-zero arm of the curve, and
    // apply_fee(amount, 0) must be a true no-op.
    let h = setup_with_fees(1_000_000, 10_000, 0, 0);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000);

    assert_eq!(client.get_fee(), 0);
    client.split(&user, &40_000); // total_supply: 10_000 -> 50_000
    assert_eq!(client.get_fee(), 0);

    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    let back = client.sell(&user, &Prediction::Yes, &shares, &0);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);

    // Round trip is a loss (CPMM slippage) but never a fee: with zero fee the
    // pool's k is unchanged by the pair of trades, so the loss is bounded by
    // slippage alone and strictly less than any 1-bps fee would cost.
    assert!(back < 1_000, "round trip must lose slippage, got {back}");
    assert_eq!(after, before - 1_000 + back);
    assert!(1_000 - back < 100, "loss must be slippage-only, got {}", 1_000 - back);

    assert_solvent(&h);
}

// ---------- pool-depth guard ----------

#[test]
fn buy_large_enough_to_exhaust_a_reserve_is_rejected() {
    // Integer floor division in cpmm_out means, for a big enough trade
    // against a shallow pool, `new_reserve_out` can floor all the way to 0
    // — reserve_out - 0 = reserve_out, so the trade would claim the ENTIRE
    // opposite reserve. Confirmed empirically before this guard existed: a
    // single 101_000_000-stroop (10.1 XLM) buy against this exact
    // 10_000-stroop seeded pool drained pool_yes from 10_000 down to 1.
    // That's not a whale-only exploit — it's a plausible trade size against
    // a modest (or organically lopsided) pool. `buy`/`sell` must reject
    // outright rather than let a reserve get driven to (near-)zero.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000_000);

    let res = client.try_buy(&user, &Prediction::Yes, &101_000_000, &0);
    assert_eq!(res, Err(Ok(Error::PoolDepthExceeded)));

    // Rejected means rejected — no state change at all.
    let m = client.get_market();
    assert_eq!(m.pool_yes, 10_000);
    assert_eq!(m.pool_no, 10_000);
    assert_solvent(&h);
}

#[test]
fn sell_large_enough_to_exhaust_a_reserve_is_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000_000);

    // Give the user a large YES position without going through buy (which
    // would itself now be capped by the same guard) — split it directly.
    client.split(&user, &500_000_000);

    let res = client.try_sell(&user, &Prediction::Yes, &101_000_000, &0);
    assert_eq!(res, Err(Ok(Error::PoolDepthExceeded)));
    assert_solvent(&h);
}

/// Smallest `collateral_amount` whose post-fee `cpmm_out` against
/// `(reserve_in, reserve_out)` lands exactly on `target_out`. `cpmm_out` is
/// monotonic in `effective_in`, so a binary search finds the boundary trade
/// without hardcoding fee-curve internals.
fn collateral_for_amount_out(h: &Harness, reserve_in: i128, reserve_out: i128, target_out: i128) -> i128 {
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let fee_bps = client.get_fee();
    let out_at = |collateral: i128| cpmm_out(reserve_in, reserve_out, apply_fee(collateral, fee_bps));
    let mut lo = 1i128;
    let mut hi = reserve_out * 1_000;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if out_at(mid) >= target_out {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    assert_eq!(out_at(lo), target_out, "no collateral amount hits target_out");
    lo
}

#[test]
fn buy_at_exactly_half_the_reserve_is_rejected() {
    // Boundary equality: `amount_out * 2 == reserve_out` must be rejected.
    // The guard is `>=`, so the exact-equality trade is on the rejected side.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000_000);

    let collateral = collateral_for_amount_out(&h, 10_000, 10_000, 5_000);
    let res = client.try_buy(&user, &Prediction::Yes, &collateral, &0);
    assert_eq!(res, Err(Ok(Error::PoolDepthExceeded)));

    let m = client.get_market();
    assert_eq!(m.pool_yes, 10_000);
    assert_eq!(m.pool_no, 10_000);
    assert_solvent(&h);
}

#[test]
fn buy_one_stroop_under_half_the_reserve_is_accepted() {
    // Adjacent case: `amount_out * 2 == reserve_out - 1` must be accepted,
    // and the pool must stay solvent afterwards.
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000_000_000);

    let collateral = collateral_for_amount_out(&h, 10_000, 10_000, 4_999);
    let total = client.buy(&user, &Prediction::Yes, &collateral, &0);
    assert_eq!(total, collateral + 4_999);

    let m = client.get_market();
    assert_eq!(m.pool_yes, 10_000 - 4_999);
    assert_eq!(m.pool_no, 10_000 + collateral);
    assert_solvent(&h);
}

#[test]
fn normal_sized_trades_are_unaffected_by_the_pool_depth_guard() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);

    // Same trade size as buy_yes_moves_price_up_and_costs_more_than_split_alone
    // — well under the pool's depth, must still succeed exactly as before.
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    assert!(shares > 1_000);
    assert_solvent(&h);
}

// ---------- regression: Cancelled redeem must stay solvent for every
// legitimate holder, not just whoever redeems first ----------

#[test]
fn cancel_redeem_stays_solvent_for_every_holder_including_treasury() {
    // Regression for a real bug: redeem's Cancelled branch used to pay
    // `by + bn` (both balances summed) per holder. `sum(all YES balances)
    // == total_supply` and `sum(all NO balances) == total_supply` are both
    // independently true (same number) — real collateral only backs ONE
    // total_supply's worth, not two. Paying `by + bn` to every holder
    // double-counted: a plain matched split (no AMM/buy/sell at all) paid
    // 2_000 back for 1_000 locked, which then starved the treasury's own,
    // completely ordinary pool-seeded redemption right after — confirmed
    // live, it panicked with "balance is not sufficient to spend".
    // Existing cancel tests only ever redeemed ONE holder and stopped, so
    // this never surfaced. This test is the one that would have caught it:
    // redeem *every* legitimate holder and confirm each one actually gets
    // paid, not just that the first one's own numbers add up.
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000); // locks 1_000 collateral for a matched 1_000 YES + 1_000 NO

    h.env.ledger().set_timestamp(h.expiry + h.grace);
    client.cancel(); // treasury credited pool_yes=pool_no=10_000 (the seed liquidity), same mechanism as settle

    let user_payout = client.redeem(&user);
    assert_eq!(user_payout, 1_000);

    // The treasury's own, otherwise-uncontroversial redemption must not be
    // starved by an earlier holder's redemption.
    let treasury_payout = client.redeem(&h.treasury);
    assert_eq!(treasury_payout, 10_000); // (10_000 + 10_000) / 2

    assert_eq!(user_payout + treasury_payout, 11_000); // == total_supply at cancellation, exactly
    assert_solvent(&h);
}

// ---------- regression: Resolved (YES/NO) redeem must stay solvent for
// every legitimate holder, not just whoever redeems first ----------

/// Builds a market with a genuinely mixed holder set — directional buyers on
/// both sides, split/LP holders, a transferred position, and the treasury's
/// own pool-seeded shares — then resolves it and redeems every holder in a
/// shuffled order, asserting the solvency invariant after each redeem.
///
/// `resolve_yes` picks which side wins; the price is set to exactly the
/// strike (YES) or just below it (NO) so the outcome is unambiguous.
fn resolved_redeem_stays_solvent_for_every_holder(resolve_yes: bool) {
    let h = setup(1_000_000, 10_000); // strike = $10,000.00
    let client = PolarisMarketClient::new(&h.env, &h.market_id);

    let yes_bettor = Address::generate(&h.env);
    let no_bettor = Address::generate(&h.env);
    let splitter = Address::generate(&h.env);
    let transferee = Address::generate(&h.env);
    fund(&h, &yes_bettor, 5_000);
    fund(&h, &no_bettor, 5_000);
    fund(&h, &splitter, 5_000);

    // Directional buyers on both sides — AMM-priced, so their share counts
    // are not round numbers and don't match what they paid in.
    client.buy(&yes_bettor, &Prediction::Yes, &1_000, &0);
    client.buy(&no_bettor, &Prediction::No, &1_000, &0);
    // A plain split/LP holder: matched YES+NO pair, no AMM involved.
    client.split(&splitter, &2_000);
    // A transferred position: the splitter hands some YES to a fresh address
    // that never traded, so it holds only one side.
    client.transfer(&splitter, &transferee, &Prediction::Yes, &700);

    assert_solvent(&h);

    h.env.ledger().set_timestamp(h.expiry);
    if resolve_yes {
        set_reflector_price_cents(&h, 1_000_000); // exactly at strike -> ResolvedYes
    } else {
        set_reflector_price_cents(&h, 999_900); // just below strike -> ResolvedNo
    }
    client.settle_via_reflector();

    let m = client.get_market();
    assert_eq!(
        m.status,
        if resolve_yes {
            MarketStatus::ResolvedYes
        } else {
            MarketStatus::ResolvedNo
        }
    );
    assert_solvent(&h);

    // Shuffled, not the order they were created in — the bug class this
    // guards against is order-dependent starvation, so the order matters.
    let holders = [
        transferee.clone(),
        h.treasury.clone(),
        no_bettor.clone(),
        splitter.clone(),
        yes_bettor.clone(),
    ];

    let supply_at_resolution = m.total_supply;
    let mut paid = 0i128;
    for holder in holders.iter() {
        let payout = client.redeem(holder);
        assert!(payout > 0, "every holder with shares must be paid");
        paid += payout;
        assert_solvent(&h);
    }

    // Every share was redeemed exactly once: total paid out equals the
    // total_supply that existed at resolution.
    assert_eq!(paid, supply_at_resolution);

    // Final state: nothing left to redeem, and the market holds no dust
    // beyond what the invariant already pins to total_supply (== 0 here).
    let final_m = client.get_market();
    assert_eq!(final_m.total_supply, 0);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&h.market_id), 0);
    assert_solvent(&h);
}

#[test]
fn resolved_yes_redeem_stays_solvent_for_every_holder_including_treasury() {
    resolved_redeem_stays_solvent_for_every_holder(true);
}

#[test]
fn resolved_no_redeem_stays_solvent_for_every_holder_including_treasury() {
    resolved_redeem_stays_solvent_for_every_holder(false);
}

// ---------- full lifecycle acceptance (#51) ----------

/// The whole user journey, chained on one market instance: initialize →
/// split → buy → sell → settle → redeem. The solvency invariant is
/// asserted after every step, not only at the end. Every other test here
/// exercises one or two of these operations in isolation.
#[test]
fn full_lifecycle_initialize_split_buy_sell_settle_redeem_stays_solvent_at_every_step() {
    // 1. initialize
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let token = token::Client::new(&h.env, &h.token_id);
    assert_eq!(client.get_market().total_supply, 10_000);
    assert_solvent(&h);

    let alice = Address::generate(&h.env); // splits, then sells some NO
    let bob = Address::generate(&h.env); // directional YES buyer
    fund(&h, &alice, 5_000);
    fund(&h, &bob, 5_000);

    // 2. split
    client.split(&alice, &2_000);
    assert_eq!(client.get_position(&alice), (2_000, 2_000));
    assert_solvent(&h);

    // 3. buy
    let bob_yes = client.buy(&bob, &Prediction::Yes, &1_000, &0);
    assert!(bob_yes > 1_000, "the swap leg must add YES on top of the split");
    assert_eq!(client.get_position(&bob), (bob_yes, 0));
    assert_solvent(&h);

    // 4. sell
    let alice_out = client.sell(&alice, &Prediction::No, &500, &0);
    assert!(alice_out > 0);
    assert_eq!(token.balance(&alice), 5_000 - 2_000 + alice_out);
    assert_eq!(client.get_position(&alice), (2_000, 1_500));
    assert_solvent(&h);

    // 5. settle: $10,000.00 == strike, so YES wins
    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000);
    let payload = build_payload(FEED_ID, 10_000_00000000, -8, h.expiry * 1_000_000);
    client.settle(&Bytes::from_slice(&h.env, &payload));
    let settled = client.get_market();
    assert_eq!(settled.status, MarketStatus::ResolvedYes);
    assert_eq!((settled.pool_yes, settled.pool_no), (0, 0));
    assert_solvent(&h);

    // 6. redeem: every YES holder (the treasury holds the swept pool), one
    // at a time, with solvency checked between each.
    let treasury_yes = client.get_position(&h.treasury).0;
    let mut paid = 0;
    for (who, yes) in [(&bob, bob_yes), (&alice, 2_000), (&h.treasury, treasury_yes)] {
        let before = token.balance(who);
        assert_eq!(client.redeem(who), yes);
        assert_eq!(token.balance(who) - before, yes);
        assert_eq!(client.get_position(who), (0, 0));
        paid += yes;
        assert_solvent(&h);
    }

    // Every outstanding YES share was paid exactly 1:1 and nothing is left
    // behind. Alice's NO was burned with her YES, worth nothing.
    assert_eq!(paid, settled.total_supply);
    assert_eq!(client.get_market().total_supply, 0);
    assert_eq!(token.balance(&h.market_id), 0);
    assert_eq!(client.try_redeem(&alice), Err(Ok(Error::NothingToRedeem)));
    assert_solvent(&h);
}

#[test]
fn get_fee_returns_typed_error_after_settlement_and_full_redemption() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);
    client.split(&user, &1_000);

    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle_via_reflector();

    // Open-market fee curve is unavailable as soon as the market finalizes.
    assert_eq!(client.try_get_fee(), Err(Ok(Error::MarketSettledOrCancelled)));

    client.redeem(&user);
    client.redeem(&h.treasury);
    assert_eq!(client.get_market().total_supply, 0);

    // The old implementation divided by this zero supply and trapped.
    assert_eq!(client.try_get_fee(), Err(Ok(Error::MarketSettledOrCancelled)));
    assert_solvent(&h);
}

// ---------- fee-driven vs price-driven pool growth (#31) ----------

fn assert_growth_identity(g: &PoolGrowth) {
    assert_eq!(
        g.pool_value,
        g.initial_liquidity + g.fee_growth + g.price_effect,
        "{g:?}"
    );
    assert_eq!(g.fee_growth, g.invariant_liquidity - g.initial_liquidity, "{g:?}");
    assert!(
        g.price_effect <= 0,
        "price movement can only cost the pool, never add to it: {g:?}"
    );
}

#[test]
fn pool_growth_on_a_fresh_market_is_all_seed() {
    let h = setup(1_000_000, 10_000);
    let g = PolarisMarketClient::new(&h.env, &h.market_id).get_pool_growth();
    assert_eq!(
        g,
        PoolGrowth {
            initial_liquidity: 10_000,
            pool_yes: 10_000,
            pool_no: 10_000,
            invariant_liquidity: 10_000,
            fee_growth: 0,
            pool_value: 10_000,
            price_effect: 0,
        }
    );
}

#[test]
fn pool_growth_separates_fee_accrual_from_price_movement() {
    // The same trade on two identical markets, except one charges no fee
    // at all. The price moves the same way on both; only one of them earns
    // fees.
    let with_fee = setup(1_000_000, 100_000);
    let no_fee = setup_with_fees(1_000_000, 100_000, 0, 0);

    let mut results = std::vec::Vec::new();
    for h in [&with_fee, &no_fee] {
        let user = Address::generate(&h.env);
        fund(h, &user, 20_000);
        let client = PolarisMarketClient::new(&h.env, &h.market_id);
        client.buy(&user, &Prediction::Yes, &10_000, &0);
        let g = client.get_pool_growth();
        assert_growth_identity(&g);
        results.push(g);
    }
    let (fee_g, free_g) = (&results[0], &results[1]);

    // Both pools are now lopsided toward NO (YES got dearer). That shows
    // up as a negative price effect on both, not as growth.
    assert!(fee_g.price_effect < 0 && free_g.price_effect < 0);
    // Without a fee the invariant is unchanged up to rounding...
    assert!(
        free_g.fee_growth.abs() <= 1,
        "a zero-fee trade is not fee growth: {free_g:?}"
    );
    // ...and with one, the 1% fee on 10_000 shows up as real growth.
    assert!(fee_g.fee_growth > 1, "{fee_g:?}");
    // The total pool size alone can't tell the two apart this cleanly:
    // both pools "grew" in raw share count from the same trade.
    assert!(fee_g.pool_yes + fee_g.pool_no > 200_000 && free_g.pool_yes + free_g.pool_no > 200_000);
}

#[test]
fn fee_growth_accumulates_across_trades_while_the_price_effect_can_unwind() {
    let h = setup(1_000_000, 100_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let bob = Address::generate(&h.env);
    let carol = Address::generate(&h.env);
    fund(&h, &bob, 50_000);
    fund(&h, &carol, 50_000);

    client.buy(&bob, &Prediction::Yes, &10_000, &0);
    let after_yes = client.get_pool_growth();
    assert_growth_identity(&after_yes);

    // An opposite trade of the same size pulls the price back toward
    // 50/50: most of the price effect unwinds, but fees only ever add up.
    client.buy(&carol, &Prediction::No, &10_000, &0);
    let after_no = client.get_pool_growth();
    assert_growth_identity(&after_no);
    assert!(after_no.fee_growth > after_yes.fee_growth);
    assert!(
        after_no.price_effect.abs() < after_yes.price_effect.abs() / 10,
        "{after_yes:?} {after_no:?}"
    );

    // Selling also pays a fee into the pool.
    let (bob_yes, _) = client.get_position(&bob);
    client.sell(&bob, &Prediction::Yes, &(bob_yes / 2), &0);
    let after_sell = client.get_pool_growth();
    assert_growth_identity(&after_sell);
    assert!(after_sell.fee_growth > after_no.fee_growth);
    assert_solvent(&h);
}

#[test]
fn split_and_merge_never_touch_pool_growth() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    client.buy(&user, &Prediction::No, &1_000, &0);
    let before = client.get_pool_growth();

    client.split(&user, &2_000);
    assert_eq!(client.get_pool_growth(), before);
    client.merge(&user, &1_500);
    assert_eq!(client.get_pool_growth(), before);
}

#[test]
fn pool_growth_is_unavailable_once_settled_and_the_treasury_holds_the_final_pool() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    client.buy(&user, &Prediction::Yes, &1_000, &0);
    let last_open = client.get_pool_growth();

    h.env.ledger().set_timestamp(h.expiry);
    set_reflector_price_cents(&h, 1_000_000);
    client.settle_via_reflector();

    // The pool was swept to the treasury, so there's nothing left to split.
    assert_eq!(client.try_get_pool_growth(), Err(Ok(Error::MarketSettledOrCancelled)));
    // The swept reserves are exactly the treasury's shares, so the final
    // breakdown is still recoverable with the same formulas.
    assert_eq!(
        client.get_position(&h.treasury),
        (last_open.pool_yes, last_open.pool_no)
    );
}

// ---------- unambiguous error names (#58) ----------

/// The #58 renames are names only. Every code a deployed caller might
/// already be matching on stays where it was.
#[test]
fn renamed_error_variants_keep_their_wire_codes() {
    assert_eq!(Error::MarketSettledOrCancelled as u32, 9);
    assert_eq!(Error::MarketExpiredAwaitingSettlement as u32, 10);
    assert_eq!(Error::ReflectorDecimalsOutOfRange as u32, 26);
    assert_eq!(Error::ReflectorDecimalsDriftedSinceInit as u32, 29);
    assert_eq!(Error::RedstoneDecimalsOutOfRange as u32, 32);
    assert_eq!(Error::RedstoneDecimalsDriftedSinceInit as u32, 33);
}

/// The pair that used to read as synonyms (`MarketNotOpen` vs
/// `TradingClosed`) on the same market, either side of `settle`.
#[test]
fn an_expired_open_market_and_a_settled_one_report_different_errors() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    client.buy(&user, &Prediction::Yes, &1_000, &0);

    // Past expiry, not yet settled: trading is over, but split/merge are not.
    h.env.ledger().set_timestamp(h.expiry);
    assert_eq!(
        client.try_buy(&user, &Prediction::Yes, &100, &0),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
    assert_eq!(
        client.try_sell(&user, &Prediction::Yes, &100, &0),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
    client.split(&user, &100);
    client.merge(&user, &100);

    // Settled: now everything but redeem/transfer reports the other code.
    set_reflector_price_cents(&h, 1_000_000);
    client.settle_via_reflector();
    assert_eq!(
        client.try_buy(&user, &Prediction::Yes, &100, &0),
        Err(Ok(Error::MarketSettledOrCancelled))
    );
    assert_eq!(
        client.try_sell(&user, &Prediction::Yes, &100, &0),
        Err(Ok(Error::MarketSettledOrCancelled))
    );
    assert_eq!(client.try_split(&user, &100), Err(Ok(Error::MarketSettledOrCancelled)));
    assert_eq!(client.try_merge(&user, &100), Err(Ok(Error::MarketSettledOrCancelled)));
    assert_solvent(&h);
}

// ---------- admin proposal lifetime (#234, mirrors vault #153) ----------

#[test]
fn expired_admin_proposal_is_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let new_admin = Address::generate(&h.env);

    client.propose_admin(&h.admin, &new_admin);
    assert_eq!(client.get_pending_admin(), Some(new_admin.clone()));

    // Jump past the 7-day proposal window.
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + 7 * DAY + 1);

    let result = client.try_accept_admin(&new_admin);
    assert_eq!(result, Err(Ok(Error::ProposalExpired)));
    assert_eq!(client.get_admin(), h.admin);
}

#[test]
fn admin_proposal_is_still_accepted_at_the_edge_of_the_window() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let new_admin = Address::generate(&h.env);

    client.propose_admin(&h.admin, &new_admin);
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + 7 * DAY);

    client.accept_admin(&new_admin);
    assert_eq!(client.get_admin(), new_admin);
}

#[test]
fn cancelled_admin_proposal_is_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let new_admin = Address::generate(&h.env);

    client.propose_admin(&h.admin, &new_admin);
    client.cancel_admin_proposal(&h.admin);
    assert_eq!(client.get_pending_admin(), None);

    let result = client.try_accept_admin(&new_admin);
    assert_eq!(result, Err(Ok(Error::NoPendingAdmin)));
    assert_eq!(client.get_admin(), h.admin);
}

#[test]
fn cancel_admin_proposal_requires_the_current_admin() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let new_admin = Address::generate(&h.env);
    client.propose_admin(&h.admin, &new_admin);

    let not_admin = Address::generate(&h.env);
    let result = client.try_cancel_admin_proposal(&not_admin);
    assert_eq!(result, Err(Ok(Error::Unauthorized)));
    // Proposal survives an unauthorized cancel attempt.
    assert_eq!(client.get_pending_admin(), Some(new_admin));
}

#[test]
fn cancel_admin_proposal_with_nothing_pending_is_rejected() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let result = client.try_cancel_admin_proposal(&h.admin);
    assert_eq!(result, Err(Ok(Error::NoPendingAdmin)));
}

#[test]
fn expired_proposal_can_be_replaced_by_a_fresh_one() {
    let h = setup(1_000_000, 10_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    let stale = Address::generate(&h.env);
    let fresh = Address::generate(&h.env);

    client.propose_admin(&h.admin, &stale);
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + 7 * DAY + 1);
    assert_eq!(client.try_accept_admin(&stale), Err(Ok(Error::ProposalExpired)));

    client.propose_admin(&h.admin, &fresh);
    client.accept_admin(&fresh);
    assert_eq!(client.get_admin(), fresh);
}
