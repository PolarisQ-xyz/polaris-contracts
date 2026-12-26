#![cfg(test)]
extern crate std;

use super::*;
use soroban_sdk::testutils::{Address as _, Events as _, Ledger, MockAuth, MockAuthInvoke};
use soroban_sdk::{token, Address, Env, IntoVal, TryFromVal};

/// Same wire-format encoder as `polaris-market/src/test.rs` — duplicated
/// deliberately, not extracted: this is test-only scaffolding for a mock
/// payload format, not production logic, so there's no drift risk the
/// shared `polaris-ctf-math` crate exists to prevent.
fn build_payload(feed_id: u32, price: i64, exponent: i16, feed_ts_micros: u64) -> std::vec::Vec<u8> {
    build_payload_with_feed_ts(feed_id, price, exponent, feed_ts_micros, Some(feed_ts_micros))
}

/// Same as `build_payload`, but lets the feed's own `feed_update_timestamp`
/// property be omitted (`None`) while the payload-level timestamp stays
/// `payload_ts_micros` — the shape that drives
/// `record_price_checkpoint`'s `unwrap_or(verified.timestamp)` fallback.
fn build_payload_with_feed_ts(
    feed_id: u32,
    price: i64,
    exponent: i16,
    payload_ts_micros: u64,
    feed_ts_micros: Option<u64>,
) -> std::vec::Vec<u8> {
    let mut b = std::vec::Vec::new();
    b.extend_from_slice(&2_479_346_549u32.to_le_bytes()); // magic
    b.extend_from_slice(&payload_ts_micros.to_le_bytes());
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

const FEED_ID: u32 = 100;
const REFLECTOR_DECIMALS: u32 = 14;
const REFLECTOR_MAX_STALENESS_SECS: u64 = 600;
const REFLECTOR_TOLERANCE_BPS: u32 = 150;

pub(super) struct Harness {
    pub(super) env: Env,
    pub(super) market_id: Address,
    pub(super) lazer_id: Address,
    pub(super) reflector_id: Address,
    pub(super) redstone_id: Address,
    pub(super) token_id: Address,
    pub(super) admin: Address,
    pub(super) treasury: Address,
}

fn default_price_oracle(
    env: &Env,
    lazer_id: &Address,
    reflector_id: &Address,
    redstone_id: &Address,
) -> PriceOracleConfig {
    PriceOracleConfig {
        lazer_contract: lazer_id.clone(),
        feed_id: FEED_ID,
        reflector: OracleFeedConfig {
            contract: reflector_id.clone(),
            asset: polaris_ctf_math::sep40::Asset::Other(soroban_sdk::Symbol::new(env, "XLM")),
            max_staleness_secs: REFLECTOR_MAX_STALENESS_SECS,
            tolerance_bps: REFLECTOR_TOLERANCE_BPS,
        },
        // Overwritten live by `initialize` regardless of what's passed
        // here — see `PriceOracleConfig`'s doc comment.
        reflector_decimals_at_init: 0,
        redstone: OracleFeedConfig {
            contract: redstone_id.clone(),
            asset: polaris_ctf_math::sep40::Asset::Stellar(redstone_id.clone()),
            max_staleness_secs: REFLECTOR_MAX_STALENESS_SECS,
            tolerance_bps: REFLECTOR_TOLERANCE_BPS,
        },
        redstone_decimals_at_init: 0,
    }
}

fn setup(initial_liquidity: i128, with_oracle: bool) -> Harness {
    setup_with_fees(initial_liquidity, with_oracle, 100, 20)
}

/// `setup` with an explicit fee curve — for the degenerate configs
/// (`min == base`, and `base == 0`) that `initialize` also accepts.
pub(super) fn setup_with_fees(
    initial_liquidity: i128,
    with_oracle: bool,
    base_fee_bps: u32,
    min_fee_bps: u32,
) -> Harness {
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
    let market_id = env.register(PolarisPerpetual, ());

    token_admin.mint(&admin, &(initial_liquidity * 1000));

    let price_oracle = if with_oracle {
        Some(default_price_oracle(&env, &lazer_id, &reflector_id, &redstone_id))
    } else {
        None
    };

    // `initialize` now rejects an oracle with no price for the configured
    // asset, so seed one on both legs before it runs.
    if with_oracle {
        let price = 1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2);
        let ts = env.ledger().timestamp();
        let oracle = default_price_oracle(&env, &lazer_id, &reflector_id, &redstone_id);
        mock_sep40::MockSep40Client::new(&env, &reflector_id).set_price(&oracle.reflector.asset, &price, &ts);
        mock_sep40::MockSep40Client::new(&env, &redstone_id).set_price(&oracle.redstone.asset, &price, &ts);
    }

    let client = PolarisPerpetualClient::new(&env, &market_id);
    client.initialize(
        &admin,
        &token_id,
        &base_fee_bps,
        &min_fee_bps,
        &treasury,
        &initial_liquidity,
        &price_oracle,
    );

    Harness {
        env,
        market_id,
        lazer_id,
        reflector_id,
        redstone_id,
        token_id,
        admin,
        treasury,
    }
}

fn fund(h: &Harness, who: &Address, amount: i128) {
    token::StellarAssetClient::new(&h.env, &h.token_id).mint(who, &amount);
}

fn set_reflector_price_cents(h: &Harness, cents: i128) {
    let client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    let price = cents * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let asset = default_price_oracle(&h.env, &h.lazer_id, &h.reflector_id, &h.redstone_id)
        .reflector
        .asset;
    client.set_price(&asset, &price, &h.env.ledger().timestamp());
}

fn set_redstone_price_cents(h: &Harness, cents: i128) {
    let client = mock_sep40::MockSep40Client::new(&h.env, &h.redstone_id);
    let price = cents * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let asset = default_price_oracle(&h.env, &h.lazer_id, &h.reflector_id, &h.redstone_id)
        .redstone
        .asset;
    client.set_price(&asset, &price, &h.env.ledger().timestamp());
}

fn assert_solvent(h: &Harness) {
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let m = client.get_market();
    let bal = token::Client::new(&h.env, &h.token_id).balance(&h.market_id);
    assert_eq!(
        bal, m.total_supply as i128,
        "collateral balance must always equal total_supply"
    );
}

// ---------- initialize ----------

#[test]
fn init_seeds_pool_and_pulls_liquidity_with_no_strike_or_expiry() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let m = client.get_market();
    assert_eq!(m.pool_yes, 10_000);
    assert_eq!(m.pool_no, 10_000);
    assert_eq!(m.total_supply, 10_000);
    assert_eq!(m.status, PerpetualStatus::Open);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&h.market_id), 10_000);
}

#[test]
fn init_without_a_price_oracle_is_allowed() {
    let h = setup(10_000, false);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    assert_eq!(client.get_price_oracle(), None);
}

#[test]
fn init_rejects_an_oversize_staleness_window_on_either_leg() {
    // The staleness comparison adds `max_staleness_secs` to an
    // oracle-supplied timestamp, so an unbounded window could overflow
    // `u64` and trap every checkpoint — capped at `MAX_STALENESS_SECS`.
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

    let mut wide_reflector = default_price_oracle(&env, &lazer_id, &reflector_id, &redstone_id);
    wide_reflector.reflector.max_staleness_secs = MAX_STALENESS_SECS + 1;
    let market_id = env.register(PolarisPerpetual, ());
    let client = PolarisPerpetualClient::new(&env, &market_id);
    assert_eq!(
        client.try_initialize(
            &admin,
            &token_id,
            &100u32,
            &20u32,
            &treasury,
            &10_000i128,
            &Some(wide_reflector)
        ),
        Err(Ok(Error::InvalidReflectorConfig)),
        "a Reflector staleness window above MAX_STALENESS_SECS must be rejected"
    );

    let mut wide_redstone = default_price_oracle(&env, &lazer_id, &reflector_id, &redstone_id);
    wide_redstone.redstone.max_staleness_secs = u64::MAX;
    let market_id = env.register(PolarisPerpetual, ());
    let client = PolarisPerpetualClient::new(&env, &market_id);
    assert_eq!(
        client.try_initialize(
            &admin,
            &token_id,
            &100u32,
            &20u32,
            &treasury,
            &10_000i128,
            &Some(wide_redstone)
        ),
        Err(Ok(Error::InvalidRedstoneConfig)),
        "same oversize cap applies to the RedStone leg"
    );
}

#[test]
fn double_initialize_rejected() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let res = client.try_initialize(
        &h.admin,
        &h.token_id,
        &100u32,
        &20u32,
        &h.treasury,
        &10_000i128,
        &Some(default_price_oracle(
            &h.env,
            &h.lazer_id,
            &h.reflector_id,
            &h.redstone_id,
        )),
    );
    assert_eq!(res, Err(Ok(Error::AlreadyInitialized)));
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
    let price = 1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let ts = env.ledger().timestamp();
    let oracle = default_price_oracle(&env, &lazer_id, &reflector_id, &redstone_id);

    // Reflector leg: decimals 31 and no price.
    let reflector_client = mock_sep40::MockSep40Client::new(&env, &reflector_id);
    reflector_client.set_decimals(&31u32);
    let client = PolarisPerpetualClient::new(&env, &env.register(PolarisPerpetual, ()));
    assert_eq!(
        client.try_initialize(
            &admin,
            &token_id,
            &100u32,
            &20u32,
            &treasury,
            &10_000i128,
            &Some(oracle.clone())
        ),
        Err(Ok(Error::ReflectorDecimalsOutOfRange)),
        "Reflector decimals are checked before its price"
    );
    reflector_client.set_decimals(&REFLECTOR_DECIMALS);

    // RedStone leg: Reflector is priced and valid; RedStone has decimals 31
    // and no price.
    reflector_client.set_price(&oracle.reflector.asset, &price, &ts);
    mock_sep40::MockSep40Client::new(&env, &redstone_id).set_decimals(&31u32);
    let client = PolarisPerpetualClient::new(&env, &env.register(PolarisPerpetual, ()));
    assert_eq!(
        client.try_initialize(
            &admin,
            &token_id,
            &100u32,
            &20u32,
            &treasury,
            &10_000i128,
            &Some(oracle)
        ),
        Err(Ok(Error::RedstoneDecimalsOutOfRange)),
        "RedStone decimals are checked before its price, matching the Reflector leg"
    );
}

// ---------- transfer ----------

#[test]
fn transfer_to_the_contract_itself_rejected() {
    let h = setup(10_000, true);
    let alice = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    let res = client.try_transfer(&alice, &h.market_id, &Prediction::Yes, &400);
    assert_eq!(res, Err(Ok(Error::InvalidRecipient)));
    assert_eq!(client.get_position(&alice), (1_000, 1_000));
    assert_solvent(&h);
}

#[test]
fn transfer_to_self_is_a_noop() {
    let h = setup(10_000, true);
    let alice = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    client.transfer(&alice, &alice, &Prediction::Yes, &400);
    assert_eq!(client.get_position(&alice), (1_000, 1_000));
    assert_solvent(&h);
}

#[test]
fn transfer_bumps_the_instance_ttl() {
    let h = setup(10_000, true);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    // Age the instance until its TTL is below the bump threshold, so a
    // transfer that failed to bump it would leave it below the threshold.
    let start = h.env.ledger().sequence();
    h.env.ledger().set_sequence_number(start + BUMP_TO - 1_000);
    client.transfer(&alice, &bob, &Prediction::Yes, &400);

    let ttl = h.env.storage().instance().get_ttl();
    assert!(ttl >= BUMP_THRESHOLD, "transfer must bump the instance TTL, got {ttl}");
}

// ---------- split / merge / buy / sell — identical mechanics to polaris-market ----------

#[test]
fn split_then_merge_round_trips_collateral() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);

    client.split(&user, &1_000i128);
    assert_eq!(client.get_position(&user).0, 1_000);
    assert_eq!(client.get_position(&user).1, 1_000);

    client.merge(&user, &1_000i128);
    assert_eq!(client.get_position(&user).0, 0);
    assert_eq!(client.get_position(&user).1, 0);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&user), 1_000);
    assert_solvent(&h);
}

// ---------- parity with polaris-market ----------

#[test]
fn sell_large_enough_to_exhaust_a_reserve_is_rejected() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 10_000);

    client.split(&user, &10_000i128);
    // Selling more YES than the pool holds must be rejected by the
    // pool-depth guard rather than draining the reserve.
    let res = client.try_sell(&user, &Prediction::Yes, &20_000i128, &0i128);
    assert!(res.is_err(), "sell exceeding pool depth must be rejected");
    assert_solvent(&h);
}

#[test]
fn buy_then_sell_returns_close_to_original_minus_fees() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);

    let start = token::Client::new(&h.env, &h.token_id).balance(&user);
    client.buy(&user, &Prediction::Yes, &100i128, &1_000i128);
    let yes = client.get_position(&user).0;
    assert!(yes > 0);

    client.sell(&user, &Prediction::Yes, &yes, &0i128);
    let end = token::Client::new(&h.env, &h.token_id).balance(&user);

    // Round trip should return close to the original, minus fees and
    // any small rounding — never more than the starting balance.
    assert!(end <= start, "round trip must not create collateral");
    assert!(
        end >= start - 10,
        "round trip should return close to original minus fees"
    );
    assert_solvent(&h);
}

#[test]
fn fee_never_exceeds_base_even_if_total_supply_dips_back_toward_seed() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 10_000);

    // Grow the pool, then shrink it back toward the seed size.
    client.buy(&user, &Prediction::Yes, &5_000i128, &10_000i128);
    let yes = client.get_position(&user).0;
    client.sell(&user, &Prediction::Yes, &yes, &0i128);

    // A subsequent trade's fee must still be bounded by the base fee.
    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    client.buy(&user, &Prediction::No, &100i128, &1_000i128);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    let spent = before - after;
    assert!(spent >= 100, "must spend at least the requested amount");
    assert!(spent <= 100 + 100, "fee must never exceed the base fee");
    assert_solvent(&h);
}

#[test]
fn normal_sized_trades_are_unaffected_by_the_pool_depth_guard() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);

    // A normal-sized buy and sell should both succeed.
    client.buy(&user, &Prediction::Yes, &100i128, &1_000i128);
    let yes = client.get_position(&user).0;
    assert!(yes > 0);
    client.sell(&user, &Prediction::Yes, &yes, &0i128);
    assert_solvent(&h);
}

#[test]
fn fee_only_taken_on_swaps_never_on_split_merge_or_terminate() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);

    // split / merge must not charge a fee.
    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    client.split(&user, &1_000i128);
    client.merge(&user, &1_000i128);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(before, after, "split/merge must not charge a fee");

    // terminate must not charge a fee either.
    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    client.terminate(&h.admin);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(before, after, "terminate must not charge a fee");
    assert_solvent(&h);
}

#[test]
fn flat_fee_curve_keeps_fee_constant_across_volume_growth() {
    // min == base is a legal config: the (base - min) == 0 arm of the curve.
    let h = setup_with_fees(10_000, true, 50, 50);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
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
    let h = setup_with_fees(10_000, true, 0, 0);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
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

// ---------- get_fee after termination (#77) ----------

#[test]
fn get_fee_returns_typed_error_after_terminate_and_full_redemption() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);
    client.split(&user, &1_000);

    client.terminate(&h.admin);

    // The fee curve only describes a live AMM, so a terminated instance
    // reports a typed error rather than a meaningless value.
    assert_eq!(client.try_get_fee(), Err(Ok(Error::MarketNotOpen)));

    client.redeem(&user);
    client.redeem(&h.treasury);
    assert_eq!(client.get_market().total_supply, 0);

    // The old implementation divided by this zero supply and trapped.
    assert_eq!(client.try_get_fee(), Err(Ok(Error::MarketNotOpen)));
    assert_solvent(&h);
}

// ---------- two-step admin rotation (#245) ----------

#[test]
fn admin_rotation_moves_terminate_rights_to_the_accepted_admin() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let new_admin = Address::generate(&h.env);

    assert_eq!(client.get_pending_admin(), None);
    client.propose_admin(&h.admin, &new_admin);
    assert_eq!(client.get_pending_admin(), Some(new_admin.clone()));

    client.accept_admin(&new_admin);
    assert_eq!(client.get_pending_admin(), None);
    assert_eq!(client.get_market().admin, new_admin);

    // The old admin no longer has terminate rights.
    assert_eq!(client.try_terminate(&h.admin), Err(Ok(Error::Unauthorized)));
    assert_eq!(client.get_market().status, PerpetualStatus::Open);

    // The new admin does.
    client.terminate(&new_admin);
    assert_eq!(client.get_market().status, PerpetualStatus::Terminated);
    assert_solvent(&h);
}

#[test]
fn only_the_proposed_address_can_accept_admin() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let new_admin = Address::generate(&h.env);
    let stranger = Address::generate(&h.env);

    assert_eq!(client.try_accept_admin(&new_admin), Err(Ok(Error::NoPendingAdmin)));

    client.propose_admin(&h.admin, &new_admin);
    assert_eq!(client.try_accept_admin(&stranger), Err(Ok(Error::Unauthorized)));
    assert_eq!(client.try_accept_admin(&h.admin), Err(Ok(Error::Unauthorized)));
    assert_eq!(client.get_market().admin, h.admin);
    assert_eq!(client.get_pending_admin(), Some(new_admin));
}

#[test]
fn propose_admin_rejects_a_non_admin_caller() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let stranger = Address::generate(&h.env);
    let new_admin = Address::generate(&h.env);

    assert_eq!(
        client.try_propose_admin(&stranger, &new_admin),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.get_pending_admin(), None);
}

// ---------- decrease-only fee curve (#42) ----------

/// Same helper as `polaris-market/src/test.rs`'s `assert_last_event`.
fn assert_last_event<T, D>(h: &Harness, topics: T, data: D)
where
    T: IntoVal<Env, soroban_sdk::Vec<soroban_sdk::Val>>,
    D: IntoVal<Env, soroban_sdk::Val>,
{
    let all = h.env.events().all();
    let (_, last_topics, last_data) = all.last().expect("no events emitted");
    let want_topics = soroban_sdk::xdr::ScVal::try_from_val(&h.env, &topics.into_val(&h.env)).unwrap();
    let want_data = soroban_sdk::xdr::ScVal::try_from_val(&h.env, &data.into_val(&h.env)).unwrap();
    assert_eq!(
        soroban_sdk::xdr::ScVal::try_from_val(&h.env, &last_topics).unwrap(),
        want_topics,
        "event topics mismatch"
    );
    assert_eq!(
        soroban_sdk::xdr::ScVal::try_from_val(&h.env, &last_data).unwrap(),
        want_data,
        "event data mismatch"
    );
}

#[test]
fn set_fee_curve_rejects_any_increase_and_leaves_the_curve_untouched() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    assert_eq!(
        client.try_set_fee_curve(&101, &20),
        Err(Ok(Error::FeeIncreaseNotAllowed))
    );
    assert_eq!(
        client.try_set_fee_curve(&100, &21),
        Err(Ok(Error::FeeIncreaseNotAllowed))
    );
    let m = client.get_market();
    assert_eq!((m.base_fee_bps, m.min_fee_bps), (100, 20));
}

#[test]
fn set_fee_curve_rejects_min_above_base() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    assert_eq!(client.try_set_fee_curve(&50, &60), Err(Ok(Error::InvalidFeeBps)));
    let m = client.get_market();
    assert_eq!((m.base_fee_bps, m.min_fee_bps), (100, 20));
}

#[test]
fn set_fee_curve_rejects_after_terminate() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.terminate(&h.admin);

    assert_eq!(client.try_set_fee_curve(&50, &10), Err(Ok(Error::MarketNotOpen)));
}

#[test]
fn set_fee_curve_by_a_non_admin_fails_auth() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let stranger = Address::generate(&h.env);

    // Only the stranger has authorised this call; the stored admin has not.
    h.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &MockAuthInvoke {
            contract: &h.market_id,
            fn_name: "set_fee_curve",
            args: soroban_sdk::vec![&h.env, 50u32.into_val(&h.env), 10u32.into_val(&h.env)],
            sub_invokes: &[],
        },
    }]);
    assert!(client.try_set_fee_curve(&50, &10).is_err());
    let m = client.get_market();
    assert_eq!((m.base_fee_bps, m.min_fee_bps), (100, 20));
}

#[test]
fn set_fee_curve_emits_fee_set_with_old_and_new_values() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.set_fee_curve(&80, &15);
    assert_last_event(&h, (symbol_short!("fee_set"),), (100u32, 20u32, 80u32, 15u32));
}

// ---------- unambiguous error names (#59) ----------

/// Same names-only rename as `polaris-market` (#58): every wire code stays
/// exactly where a deployed caller might already be matching on it.
#[test]
fn renamed_error_variants_keep_their_wire_codes() {
    assert_eq!(Error::ReflectorDecimalsOutOfRange as u32, 22);
    assert_eq!(Error::ReflectorDecimalsDriftedSinceInit as u32, 25);
    assert_eq!(Error::RedstoneDecimalsOutOfRange as u32, 28);
    assert_eq!(Error::RedstoneDecimalsDriftedSinceInit as u32, 29);
}

// ---------- checkpoint ordering and future bound ----------

/// $10.00 at exponent -5, matching the SEP-40 legs seeded by `setup`.
const CHECKPOINT_PRICE: i64 = 1_000_000;
const CHECKPOINT_EXPONENT: i16 = -5;

fn checkpoint_payload(h: &Harness, feed_ts_secs: u64) -> Bytes {
    Bytes::from_slice(
        &h.env,
        &build_payload(FEED_ID, CHECKPOINT_PRICE, CHECKPOINT_EXPONENT, feed_ts_secs * 1_000_000),
    )
}

#[test]
fn replayed_checkpoint_returns_stale_checkpoint() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let payload = checkpoint_payload(&h, now);

    client.record_price_checkpoint(&payload);
    assert_eq!(client.get_market().last_price_at, now);

    assert_eq!(
        client.try_record_price_checkpoint(&payload),
        Err(Ok(Error::StaleCheckpoint))
    );
    let older = checkpoint_payload(&h, now - 1);
    assert_eq!(
        client.try_record_price_checkpoint(&older),
        Err(Ok(Error::StaleCheckpoint))
    );
}

#[test]
fn replayed_checkpoint_is_rejected_before_the_corroboration_reads() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let payload = checkpoint_payload(&h, now);
    client.record_price_checkpoint(&payload);

    // Both SEP-40 legs now diverge wildly. If the replay check still ran
    // after them this would be `OracleDivergence`; it must be the cheap
    // `StaleCheckpoint` instead.
    set_reflector_price_cents(&h, 5_000);
    set_redstone_price_cents(&h, 5_000);
    assert_eq!(
        client.try_record_price_checkpoint(&payload),
        Err(Ok(Error::StaleCheckpoint))
    );
}

#[test]
fn lazer_print_future_bound_matches_sep40_skew() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();

    let too_far = checkpoint_payload(&h, now + MAX_FUTURE_SKEW_SECS + 1);
    assert_eq!(
        client.try_record_price_checkpoint(&too_far),
        Err(Ok(Error::FuturePrice))
    );

    let at_bound = checkpoint_payload(&h, now + MAX_FUTURE_SKEW_SECS);
    client.record_price_checkpoint(&at_bound);
    assert_eq!(client.get_market().last_price_at, now + MAX_FUTURE_SKEW_SECS);
}

// ---------- init event carries the oracle wiring ----------

fn init_event_oracle_fields(h: &Harness) -> (Option<u32>, Option<Address>) {
    use soroban_sdk::testutils::Events as _;
    use soroban_sdk::{IntoVal, TryFromVal, Val};
    let init = symbol_short!("init");
    let (_, _, data) = h
        .env
        .events()
        .all()
        .iter()
        .find(|(contract, topics, _)| {
            *contract == h.market_id
                && topics
                    .first()
                    .map(|t| t.shallow_eq(&init.into_val(&h.env)))
                    .unwrap_or(false)
        })
        .expect("init event");
    let fields: (i128, u32, u32, Address, Address, Address, Option<u32>, Option<Address>) =
        <_ as TryFromVal<Env, Val>>::try_from_val(&h.env, &data).unwrap();
    (fields.6, fields.7)
}

#[test]
fn init_event_reports_configured_price_oracle() {
    let h = setup(10_000, true);
    assert_eq!(init_event_oracle_fields(&h), (Some(FEED_ID), Some(h.lazer_id.clone())));
}

#[test]
fn init_event_reports_no_price_oracle() {
    let h = setup(10_000, false);
    assert_eq!(init_event_oracle_fields(&h), (None, None));
}

// ---------- get_pool_growth parity with polaris-market ----------

#[test]
fn get_pool_growth_matches_shared_math_and_identity() {
    let h = setup(10_000, false);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    let fresh = client.get_pool_growth();
    assert_eq!(fresh, polaris_ctf_math::pool_growth(10_000, 10_000, 10_000));
    assert_eq!(fresh.fee_growth, 0);
    assert_eq!(fresh.price_effect, 0);

    let user = Address::generate(&h.env);
    fund(&h, &user, 2_000);
    client.buy(&user, &Prediction::Yes, &1_000, &0);
    client.sell(&user, &Prediction::Yes, &500, &0);

    let m = client.get_market();
    let g = client.get_pool_growth();
    assert_eq!(
        g,
        polaris_ctf_math::pool_growth(m.pool_yes, m.pool_no, m.initial_liquidity)
    );
    assert_eq!(g.pool_value, g.initial_liquidity + g.fee_growth + g.price_effect);
    assert!(g.fee_growth > 0);
    assert!(g.price_effect <= 0);
}

#[test]
fn get_pool_growth_returns_market_not_open_after_terminate() {
    let h = setup(10_000, false);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.terminate(&h.admin);
    assert_eq!(client.try_get_pool_growth(), Err(Ok(Error::MarketNotOpen)));
}
