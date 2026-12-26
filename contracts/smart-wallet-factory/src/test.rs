#![cfg(test)]
extern crate std;

use super::*;
use soroban_sdk::{testutils::Address as _, Env};

// Real compiled child-contract WASM, built by
// `cargo build --release --target wasm32v1-none -p polaris-smart-wallet`.
// A factory necessarily deploys *some* real contract code, so exercising it
// against a stub Rust struct wouldn't test the thing that actually matters
// here (deploy_v2 + cross-contract init in one atomic call).
const SMART_WALLET_WASM: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/polaris_smart_wallet.wasm");

// A second, totally unrelated real contract — stands in for "whatever an
// attacker might have tried to pass as wasm_hash back when deploy() took
// one as a parameter" in the regression test below.
const OTHER_WASM: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/polaris_mock_lazer.wasm");

fn sample_pk(env: &Env, tag: u8) -> BytesN<65> {
    let mut bytes = [tag; 65];
    bytes[0] = 4; // uncompressed SEC1 point prefix
    BytesN::from_array(env, &bytes)
}

const TEST_ORIGIN: &[u8] = b"https://polaris-frontend-iota.vercel.app";

fn test_origin(env: &Env) -> Bytes {
    Bytes::from_slice(env, TEST_ORIGIN)
}

/// Registers a factory, uploading the real smart-wallet wasm and pinning it
/// (plus a fixed origin) through the `__constructor` — the setup every test
/// below needs before `deploy` will do anything.
fn setup(env: &Env) -> (Address, BytesN<32>) {
    env.mock_all_auths();
    let wasm_hash = env.deployer().upload_contract_wasm(SMART_WALLET_WASM);
    let admin = Address::generate(env);
    let factory_id = env.register(SmartWalletFactory, (&admin, &wasm_hash, &test_origin(env)));
    (factory_id, wasm_hash)
}

#[test]
fn resolve_matches_what_deploy_actually_produces() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 1);
    let client = SmartWalletFactoryClient::new(&env, &factory_id);

    // resolve() is a pure computation with no deployment — check it against
    // itself for idempotency, then against the real deployed address.
    let resolved_before = client.resolve(&pk);
    let deployed_address = client.deploy(&pk);
    let resolved_after = client.resolve(&pk);

    assert_eq!(resolved_before, deployed_address);
    assert_eq!(resolved_after, deployed_address);
}

#[test]
fn is_deployed_is_false_before_deploy_and_true_after() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 3);
    let client = SmartWalletFactoryClient::new(&env, &factory_id);

    assert!(!client.is_deployed(&pk));
    let (resolved, deployed_before) = client.resolve_with_status(&pk);
    assert!(!deployed_before);

    let address = client.deploy(&pk);

    assert!(client.is_deployed(&pk));
    let (resolved_after, deployed_after) = client.resolve_with_status(&pk);
    assert!(deployed_after);
    assert_eq!(resolved, address);
    assert_eq!(resolved_after, address);
}

#[test]
fn resolve_differs_for_different_keys() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let client = SmartWalletFactoryClient::new(&env, &factory_id);

    let addr1 = client.resolve(&sample_pk(&env, 1));
    let addr2 = client.resolve(&sample_pk(&env, 2));
    assert_ne!(addr1, addr2);
}

#[test]
fn same_key_resolves_differently_under_two_factory_instances() {
    // The portability claim in the module doc is scoped to a single factory
    // instance: the same passkey resolves to the same address only for
    // frontends pointing at *this* factory. After a factory redeploy, the
    // same key yields a different address. This test pins that limitation
    // so readers don't assume addresses are globally stable.
    let env = Env::default();
    let (factory_a, _) = setup(&env);
    let (factory_b, _) = setup(&env);
    assert_ne!(
        factory_a, factory_b,
        "sanity check: the two factories really are distinct"
    );

    let pk = sample_pk(&env, 5);
    let client_a = SmartWalletFactoryClient::new(&env, &factory_a);
    let client_b = SmartWalletFactoryClient::new(&env, &factory_b);

    let addr_a = client_a.resolve(&pk);
    let addr_b = client_b.resolve(&pk);
    assert_ne!(
        addr_a, addr_b,
        "the same key must resolve to different addresses under different factory instances",
    );

    // And the deployed addresses follow the same factory-scoped rule.
    let deployed_a = client_a.deploy(&pk);
    let deployed_b = client_b.deploy(&pk);
    assert_eq!(deployed_a, addr_a);
    assert_eq!(deployed_b, addr_b);
    assert_ne!(deployed_a, deployed_b);
}

#[test]
fn deployed_wallet_is_initialized_with_the_given_key() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 2);

    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let wallet_address = client.deploy(&pk);

    // Not `SmartWalletClient` (that's the sibling crate, and pulling it in
    // just for a test would reintroduce the wasm-hash coupling this file is
    // trying to isolate) — invoke the deployed contract's `get_public_key`
    // by symbol directly, which is enough to prove `init` actually ran
    // against the right address with the right key.
    let stored_pk: BytesN<65> = env.invoke_contract(
        &wallet_address,
        &soroban_sdk::Symbol::new(&env, "get_public_key"),
        soroban_sdk::vec![&env],
    );
    assert_eq!(stored_pk, pk);
}

#[test]
fn deploy_emits_a_deploy_event_indexing_the_wallet() {
    use soroban_sdk::testutils::Events as _;
    use soroban_sdk::{Symbol, TryIntoVal};

    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 9);

    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let wallet_address = client.deploy(&pk);

    let events = env.events().all();
    let (contract, topics, data) = events.last().expect("deploy must emit an event");
    assert_eq!(contract, factory_id);
    assert_eq!(topics.len(), 2);
    let topic0: Symbol = topics.get(0).unwrap().try_into_val(&env).unwrap();
    let topic1: Address = topics.get(1).unwrap().try_into_val(&env).unwrap();
    assert_eq!(topic0, symbol_short!("deploy"));
    assert_eq!(topic1, wallet_address);
    let emitted_pk: BytesN<65> = data.try_into_val(&env).unwrap();
    assert_eq!(emitted_pk, pk);
}

#[test]
fn deployed_wallet_is_bound_to_the_factorys_pinned_origin() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 7);

    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let wallet_address = client.deploy(&pk);

    let stored_origin: Bytes = env.invoke_contract(
        &wallet_address,
        &soroban_sdk::Symbol::new(&env, "get_origin"),
        soroban_sdk::vec![&env],
    );
    assert_eq!(stored_origin, test_origin(&env));
}

#[test]
fn deploy_with_malformed_key_fails_atomically() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let client = SmartWalletFactoryClient::new(&env, &factory_id);

    let mut bytes = [9u8; 65];
    bytes[0] = 0x02; // compressed prefix, not an uncompressed SEC1 point
    let bad_pk = BytesN::from_array(&env, &bytes);

    let result = client.try_deploy(&bad_pk);
    assert!(result.is_err());

    // The child's `init` rejected the key, so the whole deploy rolled back:
    // no contract exists at the address `resolve` predicts for that key.
    let predicted = client.resolve(&bad_pk);
    let stored_pk: Result<BytesN<65>, _> = env.try_invoke_contract(
        &predicted,
        &soroban_sdk::Symbol::new(&env, "get_public_key"),
        soroban_sdk::vec![&env],
    );
    assert!(stored_pk.is_err());
}

#[test]
fn same_public_key_cannot_deploy_twice() {
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 3);

    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let first = client.deploy(&pk);

    let second = client.try_deploy(&pk);
    assert_eq!(
        second,
        Ok(Ok(first.clone())),
        "a second deploy for the same passkey must return the existing address"
    );
    assert_eq!(client.resolve(&pk), first);
}

#[test]
fn constructor_stores_the_admin() {
    let env = Env::default();
    env.mock_all_auths();
    let wasm_hash = env.deployer().upload_contract_wasm(SMART_WALLET_WASM);
    let admin = Address::generate(&env);
    let factory_id = env.register(SmartWalletFactory, (&admin, &wasm_hash, &test_origin(&env)));
    let client = SmartWalletFactoryClient::new(&env, &factory_id);

    assert_eq!(client.get_admin(), admin);
}

#[test]
fn constructed_factory_is_immediately_usable() {
    let env = Env::default();
    env.mock_all_auths();
    // A factory can no longer be registered unconfigured: the constructor
    // (#95) runs atomically with the deploy, so there is no window in which
    // `deploy` could observe missing wasm/origin state.
    let wasm_hash = env.deployer().upload_contract_wasm(SMART_WALLET_WASM);
    let admin = Address::generate(&env);
    let factory_id = env.register(SmartWalletFactory, (&admin, &wasm_hash, &test_origin(&env)));
    let client = SmartWalletFactoryClient::new(&env, &factory_id);

    let result = client.try_deploy(&sample_pk(&env, 4));
    assert!(result.is_ok(), "a constructed factory must be immediately usable");
}

#[test]
fn constructor_cannot_be_rerun_to_repin_config() {
    let env = Env::default();
    env.mock_all_auths();
    let (factory_id, wasm_hash) = setup(&env);
    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let original_admin = client.get_admin();

    // The constructor is the only setup path and runs exactly once, at
    // deploy time. Invoking it again on a live factory must fail and must
    // not replace the admin.
    use soroban_sdk::IntoVal as _;
    let other_admin = Address::generate(&env);
    let rerun: Result<(), _> = env.try_invoke_contract(
        &factory_id,
        &soroban_sdk::Symbol::new(&env, "__constructor"),
        soroban_sdk::vec![
            &env,
            other_admin.into_val(&env),
            wasm_hash.into_val(&env),
            test_origin(&env).into_val(&env),
        ],
    );
    assert!(rerun.is_err(), "constructor must not be re-runnable");
    assert_eq!(client.get_admin(), original_admin);
}

#[test]
fn constructor_requires_the_admins_own_authorization() {
    // No env.mock_all_auths() here — the point is that *nothing* is
    // pre-authorized, so the constructor must fail rather than silently
    // succeeding for an admin whose signature was never actually provided.
    let env = Env::default();
    let wasm_hash = env.deployer().upload_contract_wasm(SMART_WALLET_WASM);
    let admin = Address::generate(&env);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        env.register(SmartWalletFactory, (&admin, &wasm_hash, &test_origin(&env)));
    }));
    assert!(
        result.is_err(),
        "constructor without the admin's authorization must fail, not succeed"
    );
}

// ---------- origin validation at construction ----------

/// Registers a factory with `origin` and reports whether the constructor
/// accepted it. `env.register` panics when the constructor returns an error,
/// so a panic here means the origin was rejected.
fn constructor_accepts(origin: &[u8]) -> bool {
    let env = Env::default();
    env.mock_all_auths();
    let wasm_hash = env.deployer().upload_contract_wasm(SMART_WALLET_WASM);
    let admin = Address::generate(&env);
    let origin = Bytes::from_slice(&env, origin);

    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        env.register(SmartWalletFactory, (&admin, &wasm_hash, &origin));
    }))
    .is_ok()
}

#[test]
fn constructor_accepts_well_formed_origins() {
    let accepted: [&[u8]; 5] = [
        b"https://polaris-frontend-iota.vercel.app",
        b"https://polaris.xyz",
        b"https://localhost:3000",
        b"http://localhost",
        b"http://localhost:8080",
    ];
    for origin in accepted {
        assert!(
            constructor_accepts(origin),
            "origin should be accepted: {}",
            std::string::String::from_utf8_lossy(origin)
        );
    }
}

#[test]
fn constructor_rejects_malformed_origins() {
    let rejected: [&[u8]; 18] = [
        b"",
        b"https://",
        b"https://polaris.xyz/",
        b"https://polaris.xyz/app",
        b"https://polaris.xyz?x=1",
        b"https://polaris.xyz#frag",
        b"http://polaris.xyz",
        b"ftp://polaris.xyz",
        b"polaris.xyz",
        b"https://user@polaris.xyz",
        b"http://localhost.attacker.com",
        b"http://localhostevil",
        b"https://:",
        b"https://a..b",
        b"https://host:",
        b"https://host:1:2",
        b"https://host:123456",
        b"https://Polaris.xyz",
    ];
    for origin in rejected {
        assert!(
            !constructor_accepts(origin),
            "origin should be rejected: {}",
            std::string::String::from_utf8_lossy(origin)
        );
    }
}

// ---------- regression: deploy() always uses the pinned wasm, no matter
// what a caller might wish it would use instead ----------

#[test]
fn deploy_always_uses_the_pinned_wasm_never_a_caller_choice() {
    // Regression for a real, confirmed-exploitable bug: deploy() used to
    // take `wasm_hash` as a free parameter, with no `require_auth()`
    // either. Since the deployed address is a pure function of (this
    // factory, sha256(public_key)) — the same formula `resolve()` exposes
    // as a public read for anyone to compute in advance — an attacker who
    // learned a victim's public key before the legitimate deploy
    // transaction landed (e.g. watching it sit in the network's public
    // mempool) could race a `deploy(victim_pk, attacker_wasm_hash)` ahead
    // of it. `deploy_v2` at a given (deployer, salt) only ever succeeds
    // once, so whichever call landed first would *permanently* own that
    // address — a malicious contract designed to look like a smart-wallet
    // while authorizing whatever the attacker wanted would then be able to
    // take anything later sent to what the whole system believed was the
    // victim's wallet.
    //
    // There is no longer a wasm_hash parameter to attack — this test
    // documents that fact structurally (deploy only ever takes a public
    // key) and confirms the wasm actually deployed is the one pinned at
    // initialize, not `OTHER_WASM`, by checking the deployed contract
    // answers to the real smart-wallet's interface.
    let env = Env::default();
    let (factory_id, pinned_wasm_hash) = setup(&env);
    assert_ne!(
        pinned_wasm_hash,
        env.deployer().upload_contract_wasm(OTHER_WASM),
        "sanity check: the two wasms really are different",
    );

    let pk = sample_pk(&env, 6);
    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let wallet_address = client.deploy(&pk);
    assert_eq!(client.resolve(&pk), wallet_address);

    // The wallet at the address the factory reports must be the pinned
    // smart-wallet implementation: it answers the real interface and is
    // initialized with the key the caller asked for.
    let stored_pk: BytesN<65> = env.invoke_contract(
        &wallet_address,
        &soroban_sdk::Symbol::new(&env, "get_public_key"),
        soroban_sdk::vec![&env],
    );
    assert_eq!(stored_pk, pk);
}

#[test]
fn deployed_wallet_is_bound_to_the_origin_host_rp_id_hash() {
    // The rpIdHash a wallet pins is sha256 of the factory origin's host
    // (no scheme, no port), i.e. the WebAuthn rpId for that origin.
    let env = Env::default();
    let (factory_id, _) = setup(&env);
    let pk = sample_pk(&env, 8);

    let client = SmartWalletFactoryClient::new(&env, &factory_id);
    let wallet_address = client.deploy(&pk);

    let stored: BytesN<32> = env.invoke_contract(
        &wallet_address,
        &soroban_sdk::Symbol::new(&env, "get_rp_id_hash"),
        soroban_sdk::vec![&env],
    );
    let expected = env
        .crypto()
        .sha256(&Bytes::from_slice(&env, b"polaris-frontend-iota.vercel.app"));
    assert_eq!(stored, BytesN::from_array(&env, &expected.to_array()));
}
