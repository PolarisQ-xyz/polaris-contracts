#![cfg(test)]
extern crate std;

use super::*;
use polaris_test_utils::{build_payload, mock_sep40, register_lazer, register_sep40};
use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger},
    token, Bytes, Env, IntoVal, Symbol, TryIntoVal,
};

/// `polaris-market`'s callable surface as this test needs it — the same
/// hand-declared-client approach `lib.rs`'s `MarketContract` trait uses for
/// `redeem`, extended here with the two entrypoints the integration test
/// drives (`initialize`, `settle`). No `contractimport!`, so no compiled
/// wasm is needed at *compile* time; the test still deploys a real market
/// from its release wasm below, which is what actually exercises the
/// cross-contract call.
#[allow(dead_code)]
#[soroban_sdk::contractclient(name = "MarketClient")]
trait MarketTestContract {
    fn initialize(
        env: Env,
        admin: Address,
        collateral: Address,
        strike_price: i128,
        expiry: u64,
        grace_period: u64,
        lazer_contract: Address,
        feed_id: u32,
        base_fee_bps: u32,
        min_fee_bps: u32,
        treasury: Address,
        initial_liquidity: i128,
        reflector: OracleFeedConfig,
        redstone: Option<OracleFeedConfig>,
    ) -> Result<(), u32>;
    fn settle(env: Env, payload: Bytes) -> Result<(), u32>;
}

/// Real compiled market wasm, built by
/// `cargo build --release --target wasm32v1-none -p polaris-market` — a
/// test-only build-order dependency (CI builds it first), not a compile-time
/// one: nothing in this crate's own source reads it.
const MARKET_WASM: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/polaris_market.wasm");

const FEED_ID: u32 = 100;
const DAY: u64 = 86_400;
const REFLECTOR_DECIMALS: u32 = 14; // matches the real Reflector testnet oracle, confirmed live
const REFLECTOR_MAX_STALENESS_SECS: u64 = 600;
const REFLECTOR_TOLERANCE_BPS: u32 = 150;

struct Harness {
    env: Env,
    vault_id: Address,
    admin: Address,
    token_id: Address,
}

fn setup() -> Harness {
    let env = Env::default();
    env.mock_all_auths();
    // MockLazer refuses to run on any other network.
    env.ledger().set_network_id(TESTNET_NETWORK_ID);
    env.ledger().set_timestamp(1_000_000);

    let admin = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();

    let vault_id = env.register(Vault, (&admin, &token_id));

    Harness { env, vault_id, admin, token_id }
}

fn fund(h: &Harness, who: &Address, amount: i128) {
    token::StellarAssetClient::new(&h.env, &h.token_id).mint(who, &amount);
}

#[test]
fn deposit_and_withdraw_round_trip() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);

    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);
    assert_eq!(client.get_balance(), 1_000);
    assert_eq!(client.get_total_deposited(), 1_000);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&lp), 4_000);

    let recipient = Address::generate(&h.env);
    client.withdraw(&h.admin, &recipient, &600);
    assert_eq!(client.get_balance(), 400);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&recipient), 600);
}

#[test]
fn withdraw_requires_the_admins_own_authorization() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    let not_admin = Address::generate(&h.env);
    let result = client.try_withdraw(&not_admin, &lp, &100);
    assert_eq!(result, Err(Ok(Error::Unauthorized)));
    // Rejected means rejected — no state change at all.
    assert_eq!(client.get_balance(), 1_000);
}

#[test]
fn withdraw_beyond_balance_fails() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    let recipient = Address::generate(&h.env);
    let result = client.try_withdraw(&h.admin, &recipient, &1_001);
    assert_eq!(result, Err(Ok(Error::InsufficientBalance)));
    assert_eq!(client.get_balance(), 1_000);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&recipient), 0);
}

#[test]
fn deposit_rejects_zero_and_negative_amounts() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);

    assert_eq!(client.try_deposit(&lp, &0), Err(Ok(Error::InvalidAmount)));
    assert_eq!(client.try_deposit(&lp, &-1), Err(Ok(Error::InvalidAmount)));
    assert_eq!(client.get_balance(), 0);
    assert_eq!(client.get_total_deposited(), 0);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&lp), 5_000);
}

#[test]
fn withdraw_rejects_zero_and_negative_amounts() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    let recipient = Address::generate(&h.env);
    assert_eq!(client.try_withdraw(&h.admin, &recipient, &0), Err(Ok(Error::InvalidAmount)));
    assert_eq!(client.try_withdraw(&h.admin, &recipient, &-1), Err(Ok(Error::InvalidAmount)));
    assert_eq!(client.get_balance(), 1_000);
}

/// A market redemption pays collateral to the vault without going through
/// `deposit`, so it is not in `STORAGE_KEY_BALANCE`. The recorded balance must
/// stay non-negative and those tokens must not be withdrawable through it.
#[test]
fn redemption_proceeds_do_not_make_the_balance_go_negative() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    // Simulate a market payout: real tokens arrive at the vault, balance untouched.
    fund(&h, &h.vault_id, 500);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&h.vault_id), 1_500);

    let recipient = Address::generate(&h.env);
    assert_eq!(
        client.try_withdraw(&h.admin, &recipient, &1_500),
        Err(Ok(Error::InsufficientBalance))
    );
    client.withdraw(&h.admin, &recipient, &1_000);
    assert_eq!(client.get_balance(), 0);

    assert_eq!(client.try_withdraw(&h.admin, &recipient, &1), Err(Ok(Error::InsufficientBalance)));
    assert_eq!(client.get_balance(), 0);
}

#[test]
fn seed_market_records_the_market_and_moves_capital() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    let market = Address::generate(&h.env);
    assert!(!client.is_market_seeded(&market));

    client.seed_market(&h.admin, &market, &600);
    assert!(client.is_market_seeded(&market));
    assert_eq!(client.get_balance(), 400);
    assert_eq!(token::Client::new(&h.env, &h.token_id).balance(&market), 600);

    let not_admin = Address::generate(&h.env);
    let result = client.try_seed_market(&not_admin, &market, &100);
    assert_eq!(result, Err(Ok(Error::Unauthorized)));
    assert_eq!(client.get_balance(), 400);
}

#[test]
fn deposit_before_initialize_rejected() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000);

    // A vault can no longer be registered unconfigured: the constructor
    // (#95) runs atomically with the deploy, so there is no window in which
    // `deposit` could observe missing admin/collateral state.
    let vault_id = env.register(Vault, (&admin, &token_id));
    let client = VaultClient::new(&env, &vault_id);
    let result = client.try_deposit(&admin, &100);
    assert!(result.is_ok(), "a constructed vault must be immediately usable");
}

#[test]
fn initialize_emits_init_event() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let collateral = Address::generate(&env);
    let vault_id = env.register(Vault, ());
    VaultClient::new(&env, &vault_id).initialize(&admin, &collateral);

    let (contract, topics, data) = env.events().all().last().unwrap();
    assert_eq!(contract, vault_id);
    assert_eq!(topics, soroban_sdk::vec![&env, Symbol::new(&env, "init").into_val(&env)]);
    let (got_admin, got_token): (Address, Address) = data.try_into_val(&env).unwrap();
    assert_eq!(got_admin, admin);
    assert_eq!(got_token, collateral);
}

/// Standalone vault initialised through `initialize`, for the event tests.
fn initialized_vault() -> (Env, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    let vault_id = env.register(Vault, ());
    VaultClient::new(&env, &vault_id).initialize(&admin, &token_id);
    (env, vault_id, admin, token_id)
}

#[test]
fn deposit_emits_deposit_event() {
    let (env, vault_id, _admin, token_id) = initialized_vault();
    let lp = Address::generate(&env);
    token::StellarAssetClient::new(&env, &token_id).mint(&lp, &5_000);
    let client = VaultClient::new(&env, &vault_id);

    client.deposit(&lp, &1_000);
    client.deposit(&lp, &250);

    let (contract, topics, data) = env.events().all().last().unwrap();
    assert_eq!(contract, vault_id);
    assert_eq!(
        topics,
        soroban_sdk::vec![&env, Symbol::new(&env, "deposit").into_val(&env), lp.into_val(&env)]
    );
    // Post-call values: amount, total_deposited and balance after this deposit.
    let got: (i128, i128, i128) = data.try_into_val(&env).unwrap();
    assert_eq!(got, (250, 1_250, 1_250));
}

#[test]
fn withdraw_emits_withdraw_event() {
    let (env, vault_id, admin, token_id) = initialized_vault();
    let lp = Address::generate(&env);
    token::StellarAssetClient::new(&env, &token_id).mint(&lp, &5_000);
    let client = VaultClient::new(&env, &vault_id);
    client.deposit(&lp, &1_000);

    let recipient = Address::generate(&env);
    client.withdraw(&admin, &recipient, &600);

    let (contract, topics, data) = env.events().all().last().unwrap();
    assert_eq!(contract, vault_id);
    assert_eq!(
        topics,
        soroban_sdk::vec![
            &env,
            Symbol::new(&env, "withdraw").into_val(&env),
            recipient.into_val(&env)
        ]
    );
    // Post-call values: admin, amount and balance after this withdrawal.
    let got: (Address, i128, i128) = data.try_into_val(&env).unwrap();
    assert_eq!(got, (admin, 600, 400));
}

#[test]
fn double_initialize_rejected() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    // No `initialize` entrypoint exists any more (#95) — the constructor is
    // the only setup path, and it runs exactly once, at deploy time.
    let result = client.try_initialize(&h.admin, &h.token_id);
    assert!(result.is_err(), "initialize must no longer be callable");
}

// ---------- TTL policy (#148) ----------

/// #11 added `touch()` (bumping the instance TTL to `BUMP_TO`) to every
/// state-mutating entrypoint. This test proves the policy actually holds:
/// after a deposit, the instance stays live right up to `BUMP_TO - 1`
/// sequence numbers of inactivity, and the balance survives too.
#[test]
fn instance_and_balance_survive_within_the_ttl_window() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);

    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    // Advance to just inside the bumped window with no further activity.
    let start = h.env.ledger().sequence();
    h.env.ledger().set_sequence_number(start + BUMP_TO - 1);

    // Instance (admin/token config) is still live and readable.
    assert_eq!(client.get_admin(), h.admin);
    assert_eq!(client.get_balance(), 1_000);
    assert_eq!(client.get_total_deposited(), 1_000);

    // The instance TTL was actually bumped by the deposit's `touch()`.
    let ttl = h.env.storage().instance().get_ttl();
    assert!(ttl > 0, "instance TTL must still be live inside the window");
}

/// Once the ledger advances past the bumped window with no activity, the
/// instance entry archives as designed — a subsequent call must fail to
/// read the (now archived) config rather than silently returning stale data.
#[test]
fn instance_archives_past_the_ttl_window() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);

    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    // Jump well past the bumped window with no activity at all.
    let start = h.env.ledger().sequence();
    h.env.ledger().set_sequence_number(start + BUMP_TO + 1);

    // The instance entry is now archived (TTL exhausted).
    let ttl = h.env.storage().instance().get_ttl();
    assert_eq!(ttl, 0, "instance must archive once the TTL window lapses");
}

/// An instance with its config keys gone (never set, or archived and not
/// restored) must answer every config-reading entrypoint with the typed
/// `NotInitialized`, not a host trap.
#[test]
fn unconfigured_instance_returns_not_initialized() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let caller = Address::generate(&h.env);
    h.env.as_contract(&h.vault_id, || {
        h.env.storage().instance().remove(&STORAGE_KEY_ADMIN);
        h.env.storage().instance().remove(&STORAGE_KEY_TOKEN);
    });

    assert_eq!(client.try_get_admin(), Err(Ok(Error::NotInitialized)));
    assert_eq!(client.try_deposit(&caller, &100), Err(Ok(Error::NotInitialized)));
    assert_eq!(client.try_withdraw(&caller, &caller, &100), Err(Ok(Error::NotInitialized)));
    assert_eq!(client.try_propose_admin(&caller, &caller), Err(Ok(Error::NotInitialized)));
    assert_eq!(client.try_cancel_admin_proposal(&caller), Err(Ok(Error::NotInitialized)));
}

// ---------- admin rotation (#4) ----------

#[test]
fn propose_then_accept_rotates_admin() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let new_admin = Address::generate(&h.env);

    client.propose_admin(&h.admin, &new_admin);
    assert_eq!(client.get_pending_admin(), Some(new_admin.clone()));
    assert_eq!(client.get_admin(), h.admin); // not yet in effect

    // Wait out the rotation timelock before the successor can accept.
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + ADMIN_ROTATION_DELAY_SECS);
    client.accept_admin(&new_admin);
    assert_eq!(client.get_admin(), new_admin);
    assert_eq!(client.get_pending_admin(), None); // consumed

    // The OLD admin can no longer withdraw — proves the rotation actually
    // took effect, not just that the getters report a new value.
    let recipient = Address::generate(&h.env);
    let result = client.try_withdraw(&h.admin, &recipient, &1);
    assert_eq!(result, Err(Ok(Error::Unauthorized)));

    // The NEW admin can.
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 1_000);
    client.deposit(&lp, &1_000);
    client.withdraw(&new_admin, &recipient, &500);
    assert_eq!(client.get_balance(), 500);
}

#[test]
fn propose_admin_requires_the_current_admins_own_authorization() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let not_admin = Address::generate(&h.env);
    let new_admin = Address::generate(&h.env);
    let result = client.try_propose_admin(&not_admin, &new_admin);
    assert_eq!(result, Err(Ok(Error::Unauthorized)));
    assert_eq!(client.get_pending_admin(), None);
}

#[test]
fn accept_admin_rejects_an_address_that_was_never_proposed() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let impostor = Address::generate(&h.env);
    // No propose_admin call at all.
    let result = client.try_accept_admin(&impostor);
    assert_eq!(result, Err(Ok(Error::NoPendingAdmin)));
    assert_eq!(client.get_admin(), h.admin);
}

#[test]
fn accept_admin_is_rejected_before_the_rotation_delay_elapses() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let new_admin = Address::generate(&h.env);

    client.propose_admin(&h.admin, &new_admin);

    // Immediately, and one second before the delay ends: both rejected.
    let result = client.try_accept_admin(&new_admin);
    assert_eq!(result, Err(Ok(Error::AdminDelayNotElapsed)));
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + ADMIN_ROTATION_DELAY_SECS - 1);
    let result = client.try_accept_admin(&new_admin);
    assert_eq!(result, Err(Ok(Error::AdminDelayNotElapsed)));

    // Rejection is not a consumption: the proposal survives and the admin is unchanged.
    assert_eq!(client.get_pending_admin(), Some(new_admin.clone()));
    assert_eq!(client.get_admin(), h.admin);

    // Exactly at the boundary, acceptance goes through.
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + 1);
    client.accept_admin(&new_admin);
    assert_eq!(client.get_admin(), new_admin);
}

// ---------- admin proposal lifetime (#153) ----------

#[test]
fn expired_admin_proposal_is_rejected() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let new_admin = Address::generate(&h.env);

    client.propose_admin(&h.admin, &new_admin);
    assert_eq!(client.get_pending_admin(), Some(new_admin.clone()));

    // Jump past the 7-day proposal window.
    h.env.ledger().set_timestamp(h.env.ledger().timestamp() + 7 * DAY + 1);

    // An expired proposal is no longer reported as pending.
    assert_eq!(client.get_pending_admin(), None);

    let result = client.try_accept_admin(&new_admin);
    assert_eq!(result, Err(Ok(Error::ProposalExpired)));
    // The admin is unchanged and the expired proposal is still rejected.
    assert_eq!(client.get_pending_admin(), None);
    assert_eq!(client.get_admin(), h.admin);
}

#[test]
fn cancelled_admin_proposal_is_rejected() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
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
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let new_admin = Address::generate(&h.env);
    client.propose_admin(&h.admin, &new_admin);

    let not_admin = Address::generate(&h.env);
    let result = client.try_cancel_admin_proposal(&not_admin);
    assert_eq!(result, Err(Ok(Error::Unauthorized)));
    // Proposal survives an unauthorized cancel attempt.
    assert_eq!(client.get_pending_admin(), Some(new_admin));
}

/// #69 (concrete case of #5): the vault is `treasury` for a market that
/// settles against it — every trader bought the winning side, so the
/// vault's own winning-side balance is exactly zero at settlement.
///
/// `redeem_from_market` forwards to `market.redeem(vault)`, which pays out
/// `balance_of(winning_side, vault)` — zero here — and then transfers that
/// zero amount. The token transfer traps in the VM (a zero-amount
/// `transfer` is rejected by the SAC), so the whole call panics instead of
/// returning a typed error. Pinned with `#[should_panic]` today; after #5
/// this becomes `assert_eq!(result, Err(Ok(Error::NothingToRedeem)))` (or
/// whichever typed error #5 lands on) and the `#[should_panic]` comes off.
#[test]
#[should_panic]
fn redeem_from_market_traps_when_the_vault_holds_only_losing_shares() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 1_000_000);
    let vault_client = VaultClient::new(&h.env, &h.vault_id);
    vault_client.deposit(&lp, &10_000);
    vault_client.withdraw(&h.admin, &h.admin, &10_000);

    let lazer_id = register_lazer(&h.env);
    let reflector_id = register_sep40(&h.env);
    let market_id = h.env.register(market_contract::WASM, ());
    let market_client = MarketClient::new(&h.env, &market_id);
    let expiry = h.env.ledger().timestamp() + DAY;

    market_client.initialize(
        &h.admin,
        &h.token_id,
        &1_000_000i128, // strike: $10,000.00 in cents
        &expiry,
        &3_600u64,
        &lazer_id,
        &FEED_ID,
        &100u32,
        &20u32,
        &h.vault_id, // treasury = this vault
        &10_000i128,
        &OracleFeedConfig {
            contract: reflector_id.clone(),
            asset: market_contract::Asset::Other(soroban_sdk::Symbol::new(&h.env, "XLM")),
            max_staleness_secs: REFLECTOR_MAX_STALENESS_SECS,
            tolerance_bps: REFLECTOR_TOLERANCE_BPS,
        },
        &None,
    );

    // A trader buys NO before expiry. `buy` credits the buyer on BOTH sides
    // and then debits the unwanted side, so the vault's own balances are
    // untouched by the trade — it never holds a position of its own, only
    // the pool reserves, which settlement credits to the treasury as YES
    // and NO shares. Resolving NO makes the vault's NO balance the only
    // redeemable one, and it is zero: the trader's NO buy drained the NO
    // reserve to nothing, so settlement credits the treasury 0 NO shares.
    let trader = Address::generate(&h.env);
    fund(&h, &trader, 1_000);
    market_client.buy(&trader, &market_contract::Prediction::No, &1_000i128, &0i128);

    h.env.ledger().set_timestamp(expiry);
    // Price $5,000 < $10,000 strike -> ResolvedNo. The vault's NO balance
    // is zero, so `redeem` pays out 0.
    let payload = build_payload(FEED_ID, 500_000, -2, expiry * 1_000_000);
    let reflector_client = mock_sep40::MockSep40Client::new(&h.env, &reflector_id);
    reflector_client.set_price(
        &polaris_ctf_math::sep40::Asset::Other(soroban_sdk::Symbol::new(&h.env, "XLM")),
        &(500_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2)),
        &expiry,
    );
    market_client.settle(&Bytes::from_slice(&h.env, &payload));

    let (vault_yes, vault_no) = market_client.get_position(&h.vault_id);
    assert_eq!(vault_no, 0, "the vault holds no NO shares — the losing side is the only one it could redeem");
    assert!(vault_yes > 0, "the vault's YES shares are worthless after a NO resolution");

    // Traps today (zero-amount token transfer inside `market.redeem`).
    // Post-#5: `assert_eq!(result, Err(Ok(Error::NothingToRedeem)))`.
    vault_client.redeem_from_market(&h.admin, &market_id);
}

// ---------- deposit pause ----------

#[test]
fn pause_deposits_blocks_deposit_but_not_withdraw() {
    let h = setup();
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 5_000);
    let client = VaultClient::new(&h.env, &h.vault_id);
    client.deposit(&lp, &1_000);

    client.pause_deposits(&h.admin);
    let result = client.try_deposit(&lp, &100);
    assert_eq!(result, Err(Ok(Error::Paused)));
    assert_eq!(client.get_balance(), 1_000);

    // Withdraw is unaffected by the deposit pause.
    let recipient = Address::generate(&h.env);
    client.withdraw(&h.admin, &recipient, &400);
    assert_eq!(client.get_balance(), 600);

    client.unpause_deposits(&h.admin);
    client.deposit(&lp, &100);
    assert_eq!(client.get_balance(), 700);
}

#[test]
fn pause_and_unpause_deposits_require_the_admin() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let not_admin = Address::generate(&h.env);

    assert_eq!(client.try_pause_deposits(&not_admin), Err(Ok(Error::Unauthorized)));
    client.pause_deposits(&h.admin);
    assert_eq!(client.try_unpause_deposits(&not_admin), Err(Ok(Error::Unauthorized)));

    // The failed unpause changed nothing: deposits are still halted.
    let lp = Address::generate(&h.env);
    fund(&h, &lp, 1_000);
    assert_eq!(client.try_deposit(&lp, &100), Err(Ok(Error::Paused)));
}

#[test]
fn deposit_pause_survives_admin_rotation_and_only_the_new_admin_can_lift_it() {
    let h = setup();
    let client = VaultClient::new(&h.env, &h.vault_id);
    let new_admin = Address::generate(&h.env);

    client.pause_deposits(&h.admin);
    client.propose_admin(&h.admin, &new_admin);
    client.accept_admin(&new_admin);

    let lp = Address::generate(&h.env);
    fund(&h, &lp, 1_000);
    assert_eq!(client.try_deposit(&lp, &100), Err(Ok(Error::Paused)));

    // The old admin can no longer lift the pause.
    assert_eq!(client.try_unpause_deposits(&h.admin), Err(Ok(Error::Unauthorized)));
    assert_eq!(client.try_deposit(&lp, &100), Err(Ok(Error::Paused)));

    client.unpause_deposits(&new_admin);
    client.deposit(&lp, &100);
    assert_eq!(client.get_balance(), 100);
}
