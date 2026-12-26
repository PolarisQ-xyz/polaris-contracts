#![cfg(test)]
extern crate std;

use super::*;
use soroban_sdk::{testutils::Address as _, Env, String};

fn setup() -> (Env, ShareTokenClient<'static>, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(ShareToken, ());
    let client = ShareTokenClient::new(&env, &id);
    let minter = Address::generate(&env);
    client.initialize(
        &minter,
        &String::from_str(&env, "YES share"),
        &String::from_str(&env, "YES"),
    );
    (env, client, minter)
}

#[test]
fn mint_and_transfer() {
    let (env, c, _) = setup();
    let (a, b) = (Address::generate(&env), Address::generate(&env));
    c.mint(&a, &100);
    c.transfer(&a, &b, &40);
    assert_eq!(c.balance(&a), 60);
    assert_eq!(c.balance(&b), 40);
    assert_eq!(c.decimals(), 7);
}

#[test]
fn transfer_over_balance_fails() {
    let (env, c, _) = setup();
    let (a, b) = (Address::generate(&env), Address::generate(&env));
    c.mint(&a, &10);
    assert_eq!(c.try_transfer(&a, &b, &11), Err(Ok(Error::InsufficientBalance)));
}

#[test]
fn approve_and_transfer_from() {
    let (env, c, _) = setup();
    let (a, b, s) = (
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
    );
    c.mint(&a, &100);
    c.approve(&a, &s, &50, &1000);
    c.transfer_from(&s, &a, &b, &30);
    assert_eq!(c.allowance(&a, &s), 20);
    assert_eq!(c.balance(&b), 30);
    assert_eq!(
        c.try_transfer_from(&s, &a, &b, &21),
        Err(Ok(Error::InsufficientAllowance))
    );
}

#[test]
fn burn_reduces_balance() {
    let (env, c, _) = setup();
    let a = Address::generate(&env);
    c.mint(&a, &10);
    c.burn(&a, &4);
    assert_eq!(c.balance(&a), 6);
    assert_eq!(c.try_burn(&a, &7), Err(Ok(Error::InsufficientBalance)));
}

#[test]
fn double_initialize_fails() {
    let (env, c, m) = setup();
    let n = String::from_str(&env, "x");
    assert_eq!(c.try_initialize(&m, &n, &n), Err(Ok(Error::AlreadyInitialized)));
}
