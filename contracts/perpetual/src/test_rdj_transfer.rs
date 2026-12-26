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

#[test]
fn transfer_moves_shares_between_addresses() {
    let h = setup(10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    client.transfer(&alice, &bob, &Prediction::Yes, &400);
    // Only the transferred side moves; the other side is untouched.
    assert_eq!(client.get_position(&alice), (600, 1_000));
    assert_eq!(client.get_position(&bob), (400, 0));
}

#[test]
fn transfer_insufficient_balance_rejected() {
    let h = setup(10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    let res = client.try_transfer(&alice, &bob, &Prediction::Yes, &1_001);
    assert_eq!(res, Err(Ok(Error::InsufficientBalance)));
    // A sender holding nothing on that side is rejected the same way.
    let res = client.try_transfer(&bob, &alice, &Prediction::No, &1);
    assert_eq!(res, Err(Ok(Error::InsufficientBalance)));
    assert_eq!(client.get_position(&alice), (1_000, 1_000));
    assert_eq!(client.get_position(&bob), (0, 0));
}

#[test]
fn transfer_rejects_non_positive_amount() {
    let h = setup(10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    assert_eq!(
        client.try_transfer(&alice, &bob, &Prediction::Yes, &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        client.try_transfer(&alice, &bob, &Prediction::Yes, &-1),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(client.get_position(&alice), (1_000, 1_000));
}

#[test]
fn transfer_leaves_pool_reserves_and_total_supply_untouched() {
    let h = setup(10_000);
    let alice = Address::generate(&h.env);
    let bob = Address::generate(&h.env);
    fund(&h, &alice, 5_000);
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);

    client.split(&alice, &1_000);
    let before = client.get_market();
    client.transfer(&alice, &bob, &Prediction::Yes, &400);
    client.transfer(&alice, &bob, &Prediction::No, &250);
    let after = client.get_market();

    assert_eq!(after.pool_yes, before.pool_yes);
    assert_eq!(after.pool_no, before.pool_no);
    assert_eq!(after.total_supply, before.total_supply);
    // Collateral held by the contract is unchanged too: a pure position move.
    assert_eq!(
        token::Client::new(&h.env, &h.token_id).balance(&h.market_id),
        after.total_supply
    );
}
