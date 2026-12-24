#![cfg(test)]
extern crate std;

use super::*;
use polaris_test_utils::{mock_sep40, register_lazer, register_sep40};
use soroban_sdk::testutils::{Address as _, Ledger};
use soroban_sdk::{token, Address, Bytes, Env};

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

fn default_price_oracle(env: &Env, lazer_id: &Address, reflector_id: &Address, redstone_id: &Address) -> PriceOracleConfig {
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
pub(super) fn setup_with_fees(initial_liquidity: i128, with_oracle: bool, base_fee_bps: u32, min_fee_bps: u32) -> Harness {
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
    client.initialize(&admin, &token_id, &base_fee_bps, &min_fee_bps, &treasury, &initial_liquidity, &price_oracle);

    Harness { env, market_id, lazer_id, reflector_id, redstone_id, token_id, admin, treasury }
}

fn fund(h: &Harness, who: &Address, amount: i128) {
    token::StellarAssetClient::new(&h.env, &h.token_id).mint(who, &amount);
}

fn set_reflector_price_cents(h: &Harness, cents: i128) {
    let client = mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id);
    let price = cents * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let asset = default_price_oracle(&h.env, &h.lazer_id, &h.reflector_id, &h.redstone_id).reflector.asset;
    client.set_price(&asset, &price, &h.env.ledger().timestamp());
}

fn set_redstone_price_cents(h: &Harness, cents: i128) {
    let client = mock_sep40::MockSep40Client::new(&h.env, &h.redstone_id);
    let price = cents * 10i128.pow(REFLECTOR_DECIMALS - 2);
    let asset = default_price_oracle(&h.env, &h.lazer_id, &h.reflector_id, &h.redstone_id).redstone.asset;
    client.set_price(&asset, &price, &h.env.ledger().timestamp());
}

fn assert_solvent(h: &Harness) {
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let m = client.get_market();
    let bal = token::Client::new(&h.env, &h.token_id).balance(&h.market_id);
    assert_eq!(bal, m.total_supply as i128, "collateral balance must always equal total_supply");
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
        client.try_initialize(&admin, &token_id, &100u32, &20u32, &treasury, &10_000i128, &Some(wide_reflector)),
        Err(Ok(Error::InvalidReflectorConfig)),
        "a Reflector staleness window above MAX_STALENESS_SECS must be rejected"
    );

    let mut wide_redstone = default_price_oracle(&env, &lazer_id, &reflector_id, &redstone_id);
    wide_redstone.redstone.max_staleness_secs = u64::MAX;
    let market_id = env.register(PolarisPerpetual, ());
    let client = PolarisPerpetualClient::new(&env, &market_id);
    assert_eq!(
        client.try_initialize(&admin, &token_id, &100u32, &20u32, &treasury, &10_000i128, &Some(wide_redstone)),
        Err(Ok(Error::InvalidRedstoneConfig)),
        "same oversize cap applies to the RedStone leg"
    );
}

#[test]
fn double_initialize_rejected() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let res = client.try_initialize(
        &h.admin, &h.token_id, &100u32, &20u32, &h.treasury, &10_000i128,
        &Some(default_price_oracle(&h.env, &h.lazer_id, &h.reflector_id, &h.redstone_id)),
    );
    assert_eq!(res, Err(Ok(Error::AlreadyInitialized)));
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
    assert!(end >= start - 10, "round trip should return close to original minus fees");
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

// ---------- terminate / redeem (#243) ----------

#[test]
fn terminate_needs_no_price_and_pays_every_holder_at_merge_parity() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);
    client.split(&user, &1_000);

    // Wipe both oracle legs: terminate must not consult either one.
    mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id).set_none();
    mock_sep40::MockSep40Client::new(&h.env, &h.redstone_id).set_none();

    client.terminate(&h.admin);
    assert_eq!(client.get_market().status, PerpetualStatus::Terminated);

    // A matched split is worth exactly what merge() would return for it:
    // 1_000 YES + 1_000 NO pays 1_000 collateral, not 2_000.
    let before = token::Client::new(&h.env, &h.token_id).balance(&user);
    let payout = client.redeem(&user);
    assert_eq!(payout, 1_000);
    let after = token::Client::new(&h.env, &h.token_id).balance(&user);
    assert_eq!(after - before, 1_000);
    assert_solvent(&h);

    // Treasury holds the swept seed pool: 10_000 YES + 10_000 NO -> 10_000.
    let treasury_payout = client.redeem(&h.treasury);
    assert_eq!(treasury_payout, 10_000);
    assert_solvent(&h);
}

#[test]
fn terminate_stays_solvent_for_every_holder_including_treasury() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let splitter = Address::generate(&h.env);
    let trader = Address::generate(&h.env);
    fund(&h, &splitter, 1_000);
    fund(&h, &trader, 1_000);

    client.split(&splitter, &1_000);
    // A one-sided buy leaves the trader with unequal YES/NO balances, which
    // is exactly the case a per-holder `by + bn` payout would overpay.
    client.buy(&trader, &Prediction::Yes, &1_000, &0);
    assert_solvent(&h);

    client.terminate(&h.admin);
    assert_solvent(&h);

    client.redeem(&splitter);
    assert_solvent(&h);
    client.redeem(&trader);
    assert_solvent(&h);
    client.redeem(&h.treasury);
    assert_solvent(&h);
}

#[test]
fn terminate_by_non_admin_rejected() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let attacker = Address::generate(&h.env);

    assert_eq!(client.try_terminate(&attacker), Err(Ok(Error::Unauthorized)));
    assert_eq!(client.get_market().status, PerpetualStatus::Open);
    assert_solvent(&h);
}

#[test]
fn double_terminate_rejected() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.terminate(&h.admin);

    assert_eq!(client.try_terminate(&h.admin), Err(Ok(Error::AlreadyFinalized)));
    assert_solvent(&h);
}

#[test]
fn redeem_before_termination_rejected() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);
    client.split(&user, &1_000);

    assert_eq!(client.try_redeem(&user), Err(Ok(Error::NotFinalized)));
    assert_eq!(client.get_position(&user), (1_000, 1_000));
    assert_solvent(&h);
}

#[test]
fn trading_rejected_once_terminated() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    client.terminate(&h.admin);

    assert_eq!(client.try_buy(&user, &Prediction::Yes, &1_000, &0), Err(Ok(Error::MarketNotOpen)));
    assert_eq!(client.try_sell(&user, &Prediction::Yes, &1_000, &0), Err(Ok(Error::MarketNotOpen)));
    assert_eq!(client.try_split(&user, &1_000), Err(Ok(Error::MarketNotOpen)));
    assert_solvent(&h);
}

// ---------- pause / unpause ----------

#[test]
fn pause_blocks_buy_and_sell_but_not_split_merge_or_redeem() {
    let h = setup(10_000, true);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.pause();
    assert!(client.is_paused());

    assert_eq!(client.try_buy(&user, &Prediction::Yes, &1_000, &0), Err(Ok(Error::Paused)));
    assert_eq!(client.try_sell(&user, &Prediction::Yes, &1_000, &0), Err(Ok(Error::Paused)));

    // split/merge are fixed 1:1, not AMM-priced — a pause meant to stop a
    // buggy AMM curve has no reason to also freeze these.
    client.split(&user, &1_000);
    client.merge(&user, &1_000);
    assert_solvent(&h);

    client.unpause();
    assert!(!client.is_paused());
    let shares = client.buy(&user, &Prediction::Yes, &1_000, &0);
    assert!(shares > 0);
    assert_solvent(&h);
}

#[test]
fn pause_requires_admin_auth() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.pause();
    // `mock_all_auths()` auto-approves every call regardless of caller, but
    // still records which address's `require_auth()` fired — confirming
    // it's the market's admin, not e.g. an arbitrary caller, is the
    // meaningful check here.
    let auths = h.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, h.admin);
}

#[test]
fn redeem_still_works_while_paused() {
    let h = setup(10_000, true);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);

    client.pause();
    client.terminate(&h.admin);
    // Terminated payouts are always callable, pause or not — funds already
    // resolved/terminated must never be frozen by a trading-halt switch.
    let payout = client.redeem(&user);
    assert_eq!(payout, 1_000);
    assert_solvent(&h);
}

// ---------- record_price_checkpoint ----------

/// Checkpoint prices are whole cents, as with the helpers above. Lazer's
/// payload is built at exponent -8, so `cents * 10^6` converts back to
/// exactly `cents` through `to_cents`.
const CHECKPOINT_CENTS: i128 = 1_000_000; // $10,000.00

const CPU_BUDGET_LIMIT: u64 = 70_000_000;
const MEM_BUDGET_LIMIT: u64 = 28_000_000;

fn lazer_payload(env: &Env, cents: i128, feed_ts_secs: u64) -> Bytes {
    Bytes::from_slice(env, &build_payload(FEED_ID, (cents * 1_000_000) as i64, -8, feed_ts_secs * 1_000_000))
}

fn oracle_cfg(h: &Harness) -> PriceOracleConfig {
    default_price_oracle(&h.env, &h.lazer_id, &h.reflector_id, &h.redstone_id)
}

/// Writes one SEP-40 leg's price at an explicit precision and timestamp, for
/// the cases the cents helpers can't express: a stale or future-dated leg,
/// or one whose live `decimals()` has drifted from the value pinned at init.
fn set_leg(h: &Harness, oracle_id: &Address, asset: &polaris_ctf_math::sep40::Asset, cents: i128, decimals: u32, ts: u64) {
    let client = mock_sep40::MockSep40Client::new(&h.env, oracle_id);
    client.set_decimals(&decimals);
    client.set_price(asset, &(cents * 10i128.pow(decimals - 2)), &ts);
}

fn agree_on_checkpoint_price(h: &Harness) {
    set_reflector_price_cents(h, CHECKPOINT_CENTS);
    set_redstone_price_cents(h, CHECKPOINT_CENTS);
}

fn assert_within_budget(env: &Env, label: &str) {
    let budget = env.cost_estimate().budget();
    let cpu = budget.cpu_instruction_cost();
    let mem = budget.memory_bytes_cost();
    std::println!("{label}: cpu={cpu} mem={mem}");
    assert!(cpu < CPU_BUDGET_LIMIT, "{label} CPU {cpu} exceeds {CPU_BUDGET_LIMIT}");
    assert!(mem < MEM_BUDGET_LIMIT, "{label} memory {mem} exceeds {MEM_BUDGET_LIMIT}");
}

#[test]
fn checkpoint_records_price_and_changes_nothing_else() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let user = Address::generate(&h.env);
    fund(&h, &user, 1_000);
    client.split(&user, &1_000);
    agree_on_checkpoint_price(&h);
    let before = client.get_market();
    let now = h.env.ledger().timestamp();

    client.record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));

    let after = client.get_market();
    assert_eq!(after.last_price_cents, CHECKPOINT_CENTS);
    assert_eq!(after.last_price_at, now);
    assert_eq!(after.status, before.status);
    assert_eq!(after.pool_yes, before.pool_yes);
    assert_eq!(after.pool_no, before.pool_no);
    assert_eq!(after.total_supply, before.total_supply);
    assert_eq!(client.get_position(&user), (1_000, 1_000));
    assert_solvent(&h);
}

#[test]
fn checkpoint_without_a_configured_oracle_is_rejected() {
    let h = setup(10_000, false);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::PriceOracleNotConfigured)));
    assert_eq!(client.get_market().last_price_at, 0);
}

#[test]
fn checkpoint_succeeds_when_lazer_reflector_and_redstone_all_agree() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();

    client.record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(client.get_market().last_price_cents, CHECKPOINT_CENTS);
}

#[test]
fn checkpoint_rejects_on_gross_lazer_reflector_divergence() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS * 2);
    set_redstone_price_cents(&h, CHECKPOINT_CENTS);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::OracleDivergence)));
    assert_eq!(client.get_market().last_price_at, 0, "a rejected checkpoint must not be recorded");
}

#[test]
fn checkpoint_rejects_on_redstone_divergence_even_when_reflector_agrees() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS);
    set_redstone_price_cents(&h, CHECKPOINT_CENTS * 2);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::OracleDivergence)));
    assert_eq!(client.get_market().last_price_at, 0);
}

#[test]
fn checkpoint_rejects_when_reflector_has_no_price_yet() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    mock_sep40::MockSep40Client::new(&h.env, &h.reflector_id).set_none();
    set_redstone_price_cents(&h, CHECKPOINT_CENTS);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::ReflectorPriceUnavailable)));
}

#[test]
fn checkpoint_rejects_when_redstone_has_no_price_yet() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS);
    mock_sep40::MockSep40Client::new(&h.env, &h.redstone_id).set_none();

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::RedstonePriceUnavailable)));
}

#[test]
fn checkpoint_rejects_a_stale_reflector_price() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let asset = oracle_cfg(&h).reflector.asset;
    set_leg(&h, &h.reflector_id, &asset, CHECKPOINT_CENTS, REFLECTOR_DECIMALS, now - REFLECTOR_MAX_STALENESS_SECS - 1);
    set_redstone_price_cents(&h, CHECKPOINT_CENTS);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::ReflectorPriceStale)));
}

#[test]
fn checkpoint_rejects_a_stale_redstone_price() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS);
    let asset = oracle_cfg(&h).redstone.asset;
    set_leg(&h, &h.redstone_id, &asset, CHECKPOINT_CENTS, REFLECTOR_DECIMALS, now - REFLECTOR_MAX_STALENESS_SECS - 1);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::RedstonePriceStale)));
}

#[test]
fn checkpoint_rejects_a_future_dated_reflector_price() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let asset = oracle_cfg(&h).reflector.asset;
    set_leg(&h, &h.reflector_id, &asset, CHECKPOINT_CENTS, REFLECTOR_DECIMALS, now + polaris_ctf_math::MAX_FUTURE_SKEW_SECS + 1);
    set_redstone_price_cents(&h, CHECKPOINT_CENTS);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::ReflectorPriceFutureDated)));
}

#[test]
fn checkpoint_rejects_a_future_dated_redstone_price() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS);
    let asset = oracle_cfg(&h).redstone.asset;
    set_leg(&h, &h.redstone_id, &asset, CHECKPOINT_CENTS, REFLECTOR_DECIMALS, now + polaris_ctf_math::MAX_FUTURE_SKEW_SECS + 1);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::RedstonePriceFutureDated)));
}

#[test]
fn checkpoint_rejects_when_reflectors_live_decimals_are_out_of_range() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let asset = oracle_cfg(&h).reflector.asset;
    set_leg(&h, &h.reflector_id, &asset, CHECKPOINT_CENTS, 31, now);
    set_redstone_price_cents(&h, CHECKPOINT_CENTS);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::ReflectorDecimalsOutOfRange)));
}

#[test]
fn checkpoint_rejects_when_redstones_live_decimals_are_out_of_range() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS);
    let asset = oracle_cfg(&h).redstone.asset;
    set_leg(&h, &h.redstone_id, &asset, CHECKPOINT_CENTS, 31, now);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::RedstoneDecimalsOutOfRange)));
}

#[test]
fn checkpoint_rejects_when_reflectors_decimals_drift_from_what_was_pinned_at_init() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let asset = oracle_cfg(&h).reflector.asset;
    set_leg(&h, &h.reflector_id, &asset, CHECKPOINT_CENTS, 18, now);
    set_redstone_price_cents(&h, CHECKPOINT_CENTS);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::ReflectorDecimalsDriftedSinceInit)));
}

#[test]
fn checkpoint_rejects_when_redstones_decimals_drift_from_what_was_pinned_at_init() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    set_reflector_price_cents(&h, CHECKPOINT_CENTS);
    let asset = oracle_cfg(&h).redstone.asset;
    set_leg(&h, &h.redstone_id, &asset, CHECKPOINT_CENTS, 18, now);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::RedstoneDecimalsDriftedSinceInit)));
}

#[test]
fn checkpoint_rejects_a_stale_lazer_payload() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now - 1_000));
    assert_eq!(res, Err(Ok(Error::StalePrice)));
}

#[test]
fn checkpoint_rejects_a_future_dated_lazer_payload() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now + 1_000));
    assert_eq!(res, Err(Ok(Error::FuturePrice)));
}

#[test]
fn checkpoint_rejects_a_payload_for_a_different_feed() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();
    let other_feed = Bytes::from_slice(&h.env, &build_payload(FEED_ID + 1, 100_000_000_000_000, -8, now * 1_000_000));

    let res = client.try_record_price_checkpoint(&other_feed);
    assert_eq!(res, Err(Ok(Error::FeedNotFound)));
}

#[test]
fn checkpoint_rejects_a_non_positive_lazer_price() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, 0, now));
    assert_eq!(res, Err(Ok(Error::InvalidPayload)));
}

#[test]
fn checkpoint_rejects_a_replay_that_does_not_advance_the_feed_timestamp() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();
    client.record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));

    // Both payloads are still inside the freshness window, so only
    // monotonicity can reject them.
    let older = lazer_payload(&h.env, CHECKPOINT_CENTS, now - 100);
    assert_eq!(client.try_record_price_checkpoint(&older), Err(Ok(Error::StaleCheckpoint)));
    let same = lazer_payload(&h.env, CHECKPOINT_CENTS, now);
    assert_eq!(client.try_record_price_checkpoint(&same), Err(Ok(Error::StaleCheckpoint)));
    assert_eq!(client.get_market().last_price_at, now);

    client.record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now + 10));
    assert_eq!(client.get_market().last_price_at, now + 10);
}

#[test]
fn checkpoint_rejected_after_terminate() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();
    client.terminate(&h.admin);

    let res = client.try_record_price_checkpoint(&lazer_payload(&h.env, CHECKPOINT_CENTS, now));
    assert_eq!(res, Err(Ok(Error::MarketNotOpen)));
    assert_eq!(client.get_market().last_price_at, 0);
}

#[test]
fn checkpoint_with_all_three_oracle_legs_stays_within_budget() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    agree_on_checkpoint_price(&h);
    let now = h.env.ledger().timestamp();
    let payload = lazer_payload(&h.env, CHECKPOINT_CENTS, now);

    h.env.cost_estimate().budget().reset_unlimited();
    client.record_price_checkpoint(&payload);
    assert_within_budget(&h.env, "perpetual::record_price_checkpoint");

    assert_eq!(client.get_market().last_price_cents, CHECKPOINT_CENTS);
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
    Bytes::from_slice(&h.env, &build_payload(FEED_ID, CHECKPOINT_PRICE, CHECKPOINT_EXPONENT, feed_ts_secs * 1_000_000))
}

#[test]
fn replayed_checkpoint_returns_stale_checkpoint() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();
    let payload = checkpoint_payload(&h, now);

    client.record_price_checkpoint(&payload);
    assert_eq!(client.get_market().last_price_at, now);

    assert_eq!(client.try_record_price_checkpoint(&payload), Err(Ok(Error::StaleCheckpoint)));
    let older = checkpoint_payload(&h, now - 1);
    assert_eq!(client.try_record_price_checkpoint(&older), Err(Ok(Error::StaleCheckpoint)));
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
    assert_eq!(client.try_record_price_checkpoint(&payload), Err(Ok(Error::StaleCheckpoint)));
}

#[test]
fn lazer_print_future_bound_matches_sep40_skew() {
    let h = setup(10_000, true);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let now = h.env.ledger().timestamp();

    let too_far = checkpoint_payload(&h, now + MAX_FUTURE_SKEW_SECS + 1);
    assert_eq!(client.try_record_price_checkpoint(&too_far), Err(Ok(Error::FuturePrice)));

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
            *contract == h.market_id && topics.first().map(|t| t.shallow_eq(&init.into_val(&h.env))).unwrap_or(false)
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
    assert_eq!(g, polaris_ctf_math::pool_growth(m.pool_yes, m.pool_no, m.initial_liquidity));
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
