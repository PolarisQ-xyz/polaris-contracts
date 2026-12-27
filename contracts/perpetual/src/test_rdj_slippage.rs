#![cfg(test)]
extern crate std;

use super::*;
use soroban_sdk::testutils::{Address as _, Ledger};
use soroban_sdk::{token, Address, Env};

struct Harness {
    env: Env,
    market_id: Address,
    token_id: Address,
}

/// Oracle-less perpetual (fee curve 100/20 bps), the same shape as
/// `test.rs`'s `setup(liquidity, false)`, self-contained because that
/// module's helpers are private to it.
fn setup(initial_liquidity: i128) -> Harness {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &(initial_liquidity * 1000));
    let market_id = env.register(PolarisPerpetual, ());
    PolarisPerpetualClient::new(&env, &market_id).initialize(
        &admin,
        &token_id,
        &100u32,
        &20u32,
        &treasury,
        &initial_liquidity,
        &None,
    );
    Harness {
        env,
        market_id,
        token_id,
    }
}

fn fund(h: &Harness, who: &Address, amount: i128) {
    token::StellarAssetClient::new(&h.env, &h.token_id).mint(who, &amount);
}

const POOL: i128 = 1_000_000;

#[test]
fn buy_respects_slippage_floor() {
    let h = setup(POOL);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    // `min_shares_out` far above anything 1_000 collateral can buy.
    let res = client.try_buy(&user, &Prediction::Yes, &1_000, &1_000_000_000);
    assert_eq!(res, Err(Ok(Error::SlippageExceeded)));
    // Rejected means rejected: no position was created.
    assert_eq!(client.get_position(&user), (0, 0));
}

#[test]
fn buy_slippage_floor_is_inclusive_at_the_exact_amount_out() {
    // `buy` returns `collateral_amount + amount_out`; the floor compares
    // against `amount_out` only. Same trade on identical fresh pools.
    let probe = setup(POOL);
    let user = Address::generate(&probe.env);
    fund(&probe, &user, 5_000);
    let amount_out =
        PolarisPerpetualClient::new(&probe.env, &probe.market_id).buy(&user, &Prediction::Yes, &1_000, &0) - 1_000;
    assert!(amount_out > 0);

    let h = setup(POOL);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    assert_eq!(
        client.try_buy(&user, &Prediction::Yes, &1_000, &(amount_out + 1)),
        Err(Ok(Error::SlippageExceeded))
    );
    assert!(client.try_buy(&user, &Prediction::Yes, &1_000, &amount_out).is_ok());
}

#[test]
fn sell_respects_slippage_floor() {
    let h = setup(POOL);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);
    let res = client.try_sell(&user, &Prediction::Yes, &500, &1_000_000_000);
    assert_eq!(res, Err(Ok(Error::SlippageExceeded)));
    // Rejected means rejected: shares are still held.
    assert_eq!(client.get_position(&user), (1_000, 1_000));
}

#[test]
fn sell_slippage_floor_is_inclusive_at_the_exact_collateral_out() {
    let probe = setup(POOL);
    let user = Address::generate(&probe.env);
    fund(&probe, &user, 5_000);
    let pc = PolarisPerpetualClient::new(&probe.env, &probe.market_id);
    pc.split(&user, &1_000);
    let collateral_out = pc.sell(&user, &Prediction::Yes, &500, &0);
    assert!(collateral_out > 0);

    let h = setup(POOL);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);
    assert_eq!(
        client.try_sell(&user, &Prediction::Yes, &500, &(collateral_out + 1)),
        Err(Ok(Error::SlippageExceeded))
    );
    assert_eq!(
        client.try_sell(&user, &Prediction::Yes, &500, &collateral_out),
        Ok(Ok(collateral_out))
    );
}
