//! Proptest harness for the perpetual's central claim: `terminate` followed
//! by everyone redeeming is solvent for *any* trading history.
//!
//! Mirrors `polaris-market`'s harness (random `split`/`merge`/`buy`/`sell`/
//! `transfer`, contract errors allowed, invariant checked after every op),
//! plus decrease-only `set_fee_curve` calls and a terminal `terminate` +
//! redeem-all. Sequence length is random, so termination lands at arbitrary
//! points. The RNG seed is fixed so a CI failure reproduces locally; any
//! counterexample belongs below as a named regression test replaying its ops
//! through `run`.

extern crate std;

use super::test::{assert_solvent, setup_with_fees, Harness};
use super::*;
use ::proptest::prelude::*;
use ::proptest::test_runner::RngSeed;
use polaris_test_utils::mint;
use soroban_sdk::testutils::{Address as _, EnvTestConfig};

const SEED: u64 = 250;
const CASES: u32 = 256;
const USERS: usize = 4;
/// Users plus the treasury, which trades like any other holder here.
const HOLDERS: usize = USERS + 1;
const MAX_OPS: usize = 24;
const INITIAL_LIQUIDITY: i128 = 10_000;
const USER_FUNDS: i128 = INITIAL_LIQUIDITY * 100;

#[derive(Clone, Copy, Debug)]
enum Op {
    Split {
        user: usize,
        amount: i128,
    },
    Merge {
        user: usize,
        amount: i128,
    },
    Buy {
        user: usize,
        side: Prediction,
        amount: i128,
    },
    Sell {
        user: usize,
        side: Prediction,
        amount: i128,
    },
    Transfer {
        from: usize,
        to: usize,
        side: Prediction,
        amount: i128,
    },
    /// Cuts relative to the current curve, so every call is a legal decrease.
    SetFeeCurve {
        base_cut: u32,
        min_cut: u32,
    },
}

/// "Dust" through "far more than the pool holds", covering both success and
/// rejection paths.
fn amount() -> impl Strategy<Value = i128> {
    prop_oneof![1i128..=100, 1i128..=10_000, 1i128..=1_000_000]
}

fn holder() -> impl Strategy<Value = usize> {
    0..HOLDERS
}

fn side() -> impl Strategy<Value = Prediction> {
    prop_oneof![Just(Prediction::Yes), Just(Prediction::No)]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (holder(), amount()).prop_map(|(user, amount)| Op::Split { user, amount }),
        (holder(), amount()).prop_map(|(user, amount)| Op::Merge { user, amount }),
        (holder(), side(), amount()).prop_map(|(user, side, amount)| Op::Buy { user, side, amount }),
        (holder(), side(), amount()).prop_map(|(user, side, amount)| Op::Sell { user, side, amount }),
        (holder(), holder(), side(), amount()).prop_map(|(from, to, side, amount)| Op::Transfer {
            from,
            to,
            side,
            amount
        }),
        (0u32..=300, 0u32..=50).prop_map(|(base_cut, min_cut)| Op::SetFeeCurve { base_cut, min_cut }),
    ]
}

fn check_open(h: &Harness) {
    assert_solvent(h);
    let m = PolarisPerpetualClient::new(&h.env, &h.market_id).get_market();
    assert!(
        m.pool_yes > 0 && m.pool_no > 0,
        "reserves must stay positive: {} / {}",
        m.pool_yes,
        m.pool_no
    );
}

fn run(sequence: &[Op]) {
    let mut h = setup_with_fees(INITIAL_LIQUIDITY, false, 1_000, 100);
    // Hundreds of cases: don't write a ledger snapshot file for each.
    h.env.set_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let client = PolarisPerpetualClient::new(&h.env, &h.market_id);
    let token = token::Client::new(&h.env, &h.token_id);

    let mut holders: std::vec::Vec<Address> = (0..USERS).map(|_| Address::generate(&h.env)).collect();
    holders.push(h.treasury.clone());
    for holder in &holders {
        mint(&h.env, &h.token_id, holder, USER_FUNDS);
    }

    for op in sequence {
        // Rejections are expected and ignored: a rejected op must not move
        // anything, so the invariant is checked either way.
        match *op {
            Op::Split { user, amount } => {
                let _ = client.try_split(&holders[user], &amount);
            }
            Op::Merge { user, amount } => {
                let _ = client.try_merge(&holders[user], &amount);
            }
            Op::Buy { user, side, amount } => {
                let _ = client.try_buy(&holders[user], &side, &amount, &0);
            }
            Op::Sell { user, side, amount } => {
                let _ = client.try_sell(&holders[user], &side, &amount, &0);
            }
            Op::Transfer { from, to, side, amount } => {
                let _ = client.try_transfer(&holders[from], &holders[to], &side, &amount);
            }
            Op::SetFeeCurve { base_cut, min_cut } => {
                let m = client.get_market();
                let base = m.base_fee_bps.saturating_sub(base_cut);
                let min = m.min_fee_bps.saturating_sub(min_cut).min(base);
                client.set_fee_curve(&base, &min);
            }
        }
        check_open(&h);
    }

    // Net deposits, derived from the holders' wallets rather than from the
    // contract's own accounting.
    let net_deposits: i128 = INITIAL_LIQUIDITY + holders.iter().map(|a| USER_FUNDS - token.balance(a)).sum::<i128>();

    client.terminate(&h.admin);
    assert_solvent(&h);

    let mut redeemed = 0;
    for holder in &holders {
        let (yes, no) = client.get_position(holder);
        let before = token.balance(holder);
        let expected = (yes + no) / 2;
        if expected == 0 {
            assert_eq!(client.try_redeem(holder), Err(Ok(Error::NothingToRedeem)));
        } else {
            assert_eq!(client.redeem(holder), expected);
        }
        assert_eq!(token.balance(holder) - before, expected);
        redeemed += expected;
        assert_solvent(&h);
    }

    let remaining = token.balance(&h.market_id);
    assert_eq!(
        redeemed + remaining,
        net_deposits,
        "collateral was created or destroyed"
    );
    assert!(remaining >= 0, "contract went insolvent: {remaining}");
    // Each redemption floors away at most half a stroop.
    assert!(
        remaining < HOLDERS as i128,
        "more than rounding dust left behind: {remaining}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        rng_seed: RngSeed::Fixed(SEED),
        ..ProptestConfig::default()
    })]

    #[test]
    fn terminate_then_redeem_is_solvent_for_any_history(
        sequence in ::proptest::collection::vec(op(), 0..=MAX_OPS)
    ) {
        run(&sequence);
    }
}
