#![no_std]

//! Shared CTF/AMM math and the SEP-40 oracle client, extracted from
//! `polaris-market` once `polaris-perpetual` needed the exact same pieces.
//! Deliberately `rlib`-only with no `#[contract]`/`#[contractimpl]` in this
//! crate at all (see `Cargo.toml`'s doc comment) — that's what makes it
//! safe for both contracts to depend on normally, unlike `polaris-vault`'s
//! `contractimport!` workaround for a *whole contract's* callable
//! interface, which this isn't.
//!
//! Every function here is pure (no `Env`, no storage access) except the
//! [`sep40`] module's on-chain client and [`verify_oracle_corroboration`]
//! (which only ever read). Nothing in this crate decides
//! fund-safety-critical outcomes on its own — each contract's own
//! `lib.rs` still owns every state mutation and every `require_auth()`;
//! this crate just guarantees the *math* and *verification logic* those
//! decisions are based on can't independently drift between contracts.

use core::ops::RangeInclusive;
use soroban_sdk::{contracttype, Env};

/// Persistent-entry TTL target (in ledgers) every Polaris contract extends
/// its instance/persistent storage to. Declared exactly once here so the
/// mainnet TTL policy can be tuned in one place instead of seven.
pub const BUMP_TO: u32 = 535_680;

/// Threshold below which a persistent entry is considered due for a bump.
pub const BUMP_THRESHOLD: u32 = 500_000;

/// Oracle corroboration tolerance ceiling: 1000 bps = 10%. A tolerance at or
/// above 10_000 bps would accept any divergence at all, silently disabling
/// the second-oracle cross-check; 0 would reject every price outright.
/// Shared by market, perpetual and `tools/oracle-config`.
pub const MAX_TOLERANCE_BPS: u32 = 1_000;

/// Valid `decimals` range for a SEP-40 oracle feed, derived from the
/// conversion math in [`reflector_price_to_cents`]:
///
/// - Lower bound `2`: the conversion divides by `10^(decimals - 2)`, so
///   `decimals < 2` would underflow the exponent subtraction.
/// - Upper bound `30`: `10^30` is the largest power of ten that fits in an
///   `i128` (`i128::MAX ≈ 1.7 * 10^38`), so `10^(decimals - 2)` stays
///   representable up to `decimals == 30` and overflows beyond it.
///
/// Declared exactly once here so every caller (market, perpetual, oracle
/// corroboration) shares the same bounds instead of restating them.
pub const SEP40_DECIMALS_RANGE: RangeInclusive<u32> = 2..=30;

/// Returns `true` when `decimals` is within [`SEP40_DECIMALS_RANGE`].
pub fn valid_sep40_decimals(decimals: u32) -> bool {
    SEP40_DECIMALS_RANGE.contains(&decimals)
}

/// Extends the current contract instance's TTL to `BUMP_TO` when it has
/// fallen below `BUMP_THRESHOLD`. Shared by every Polaris contract so the
/// bump window can't drift between them (see #11, #132).
pub fn touch(env: &Env) {
    env.storage().instance().extend_ttl(BUMP_THRESHOLD, BUMP_TO);
}

/// amount_out for a constant-product swap of `amount_in` (post-fee) against
/// reserves (reserve_in, reserve_out). Floors, per Soroban i128 division.
pub fn cpmm_out(reserve_in: i128, reserve_out: i128, effective_in: i128) -> i128 {
    let k = reserve_in * reserve_out;
    let new_reserve_in = reserve_in + effective_in;
    let new_reserve_out = k / new_reserve_in;
    reserve_out - new_reserve_out
}

/// Largest number of seconds an oracle print may be dated ahead of ledger
/// time. Shared by the SEP-40 legs and `polaris-perpetual`'s Lazer
/// checkpoint bound, so every leg follows one skew rule.
pub const MAX_FUTURE_SKEW_SECS: u64 = 60;

/// `get_pool_growth()`'s answer to "how much of the AMM pool is fee yield,
/// and how much is the seed plus price movement?" (#31). Every field is
/// derived from the contract's existing `pool_yes`/`pool_no`/`initial_liquidity`
/// on each call. Nothing extra is stored.
///
/// Why the split is clean: `buy`/`sell` without a fee would keep the
/// constant product `k = pool_yes * pool_no` fixed while moving the price.
/// Up to integer rounding, the fee is the only thing that grows `k`,
/// because the pool keeps the full input but pays out only against the
/// fee-reduced `effective_in`. So `sqrt(k)` is a price-independent measure
/// of depth, and its growth over the seed is fee accrual. What's left in
/// the pool's marked value is the price-driven part.
///
/// Exact identity, in collateral units (integer floors included):
/// `pool_value == initial_liquidity + fee_growth + price_effect`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[contracttype]
pub struct PoolGrowth {
    /// Seed collateral, which is also each reserve's starting depth.
    pub initial_liquidity: i128,
    pub pool_yes: i128,
    pub pool_no: i128,
    /// `floor(sqrt(pool_yes * pool_no))`: depth with the price effect
    /// removed. Equals `initial_liquidity` on a fresh market.
    pub invariant_liquidity: i128,
    /// `invariant_liquidity - initial_liquidity`. Fee accrual, plus the
    /// integer rounding in `cpmm_out`/`cpmm_sell_out`, which can go either
    /// way by about one unit of `sqrt(k)` per trade. With a nonzero fee the
    /// fee dominates, so this only goes negative on a market whose fee
    /// curve is at `0` bps, and then only by that rounding.
    pub fee_growth: i128,
    /// The pool's YES + NO shares marked at the current implied price, the
    /// same price `get_price` reports: `pool_yes * p_yes + pool_no * p_no`
    /// with `p_yes = pool_no / (pool_yes + pool_no)`, which simplifies to
    /// `floor(2 * pool_yes * pool_no / (pool_yes + pool_no))`.
    pub pool_value: i128,
    /// `pool_value - invariant_liquidity`: the price-driven part. Always
    /// `<= 0` (a harmonic mean never exceeds the geometric mean). This is
    /// the AMM's impermanent loss. It is `0` when the price is 50/50, so a
    /// round trip back to even odds leaves only fee growth.
    pub price_effect: i128,
}

/// Pure `PoolGrowth` computation shared by `polaris-market` and
/// `polaris-perpetual`. Requires `pool_yes, pool_no > 0` and
/// `pool_yes * pool_no` to fit in `i128`, the same bound `buy`/`sell`
/// already need. `pool_value` is computed as `2 * q + floor(2 * r / sum)`
/// where `product = q * sum + r`, which equals `floor(2 * product / sum)`
/// without ever forming `2 * product` (that could overflow when `product`
/// is close to `i128::MAX`).
pub fn pool_growth(pool_yes: i128, pool_no: i128, initial_liquidity: i128) -> PoolGrowth {
    let product = pool_yes * pool_no;
    let invariant_liquidity = isqrt(product);
    let sum = pool_yes + pool_no;
    let q = product / sum;
    let r = product % sum;
    // r < sum, and 2 * q <= sum (harmonic mean <= arithmetic mean), so
    // neither term can overflow.
    let pool_value = 2 * q + (2 * r) / sum;
    PoolGrowth {
        initial_liquidity,
        pool_yes,
        pool_no,
        invariant_liquidity,
        fee_growth: invariant_liquidity - initial_liquidity,
        pool_value,
        price_effect: pool_value - invariant_liquidity,
    }
}

/// Floor integer square root via Newton's method (`n` assumed >= 0).
pub fn isqrt(n: i128) -> i128 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    // `x / 2 + (x & 1)` rather than `(x + 1) / 2`: the latter overflows for
    // `n == i128::MAX` under `overflow-checks = true`. This is the same
    // ceiling of `x / 2` without ever adding to `x`.
    let mut y = x / 2 + (x & 1);
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

/// Collateral payout for selling `effective_in` (post-fee) `prediction`
/// shares straight to collateral in one call.
///
/// A naive "swap then merge" sell breaks whenever a user swaps away an
/// *entire* one-sided position: they end up holding pure opposite-side
/// shares with nothing left to merge against, and the trade silently
/// returns zero collateral. This solves the constant-product invariant
/// directly for the payout instead: find `x` (collateral out) such that
/// merging `x` of both sides out of the pool, after `effective_in` shares
/// were swapped in, preserves `k`:
///   (reserve_in + effective_in - x) * (reserve_out - x) == reserve_in * reserve_out
/// which is the quadratic `x^2 - x*S + P = 0` with `S = reserve_in +
/// effective_in + reserve_out`, `P = effective_in * reserve_out`; the
/// economically valid root is the smaller one, `x = (S - sqrt(S^2 - 4P)) / 2`.
/// This is the standard FPMM "sell" formula (as used by Gnosis's
/// conditional-token market makers), not something bespoke to this build.
///
/// # Overflow bound
/// `s * s` (with `s = reserve_in + effective_in + reserve_out`) must fit in
/// `i128` (max ~1.7e38), so `s` must stay below ~1.3e19. Real reserves are
/// bounded by XLM's total supply (~5e17 stroops), well inside that. Beyond
/// the bound the call traps cleanly (`overflow-checks = true`); nothing is
/// corrupted. See `tests/test_valreb_sell_out_bounds.rs`.
pub fn cpmm_sell_out(reserve_in: i128, reserve_out: i128, effective_in: i128) -> i128 {
    let s = reserve_in + effective_in + reserve_out;
    let p = effective_in * reserve_out;
    let disc = s * s - 4 * p;
    let sqrt_disc = isqrt(core::cmp::max(disc, 0));
    (s - sqrt_disc) / 2
}

/// Applies `fee_bps` basis points of fee to `amount`, returning the
/// post-fee amount (`amount - fee`).
///
/// The fee is rounded **up** (`(amount * fee_bps + 9_999) / 10_000`), in the
/// pool's favor: any nonzero fee on any nonzero trade charges at least 1
/// stroop, and the rounding remainder accrues to the pool rather than the
/// trader. This is the standard AMM convention — it keeps the constant-
/// product invariant monotonically non-decreasing across trades instead of
/// letting sub-stroop rounding leak value out of the pool. (The direction
/// matters more once collateral with different decimals arrives; see #29.)
pub fn apply_fee(amount: i128, fee_bps: u32) -> i128 {
    let fee = (amount * fee_bps as i128 + 9_999) / 10_000;
    amount - fee
}

/// Cost-driven fee curve: `base_fee_bps` at zero volume (`total_supply ==
/// initial_liquidity`), decaying toward `min_fee_bps` as `total_supply`
/// grows. Takes plain scalars rather than a contract-specific `Market`
/// struct (the original, pre-extraction shape) precisely so both
/// `polaris-market` and `polaris-perpetual` — which have differently-shaped
/// state structs — can share this one implementation.
///
/// `effective = min + (base - min) * initial_liquidity / total_supply`.
///
/// The result is clamped to `[min_fee_bps, base_fee_bps]` and the final
/// `i128 -> u32` conversion is checked, so this stays well-defined even if
/// the caller's own invariant `total_supply >= initial_liquidity` (true in
/// both contracts while open: every `merge`/`sell`/`redeem` can only unwind
/// collateral that `split`/`buy` actually locked; seed liquidity is never
/// itself withdrawable pre-resolution/pre-termination) is ever violated:
/// `total_supply <= 0` returns `base_fee_bps`, a supply below the seed
/// saturates at `base_fee_bps`, and a huge supply saturates at
/// `min_fee_bps`. `min_fee_bps > base_fee_bps` is treated as the empty
/// range `[base, base]`.
///
/// No input traps. If `(base - min) * initial_liquidity` would overflow
/// `i128` (a seed above ~1.7e35, far beyond any real token), the curve isn't
/// evaluated: a supply below the seed still saturates at `base_fee_bps`, and
/// any other supply is by definition huge and saturates at `min_fee_bps`.
pub fn effective_fee_bps(base_fee_bps: u32, min_fee_bps: u32, initial_liquidity: i128, total_supply: i128) -> u32 {
    if total_supply <= 0 || min_fee_bps >= base_fee_bps {
        return base_fee_bps;
    }
    let base = base_fee_bps as i128;
    let min = min_fee_bps as i128;
    let Some(product) = (base - min).checked_mul(initial_liquidity) else {
        return if total_supply < initial_liquidity {
            base_fee_bps
        } else {
            min_fee_bps
        };
    };
    // `product / total_supply` can itself be near `i128::MAX` for a tiny supply.
    let scaled = min.saturating_add(product / total_supply);
    let clamped = if scaled < min {
        min
    } else if scaled > base {
        base
    } else {
        scaled
    };
    u32::try_from(clamped).unwrap_or(base_fee_bps)
}

/// Converts a Pyth raw price (`price * 10^exponent` = USD) into integer
/// cents (`USD * 100`), staying in integer math throughout.
///
/// Rounds half away from zero (not truncation) so this agrees with
/// `reflector_price_to_cents` at the strike boundary: the resolution check
/// is `final_cents >= strike_price`, so a truncating conversion here would
/// resolve a price in the half-cent band below a strike differently than
/// the Reflector path would for the same economic price. Both conversions
/// must share one rounding rule.
pub fn to_cents(price: i64, exponent: i16) -> i128 {
    let p = price as i128;
    let e = exponent as i32 + 2;
    if e >= 0 {
        p * 10i128.pow(e as u32)
    } else {
        let divisor = 10i128.pow((-e) as u32);
        let half = divisor / 2;
        if p >= 0 {
            (p + half) / divisor
        } else {
            -((-p + half) / divisor)
        }
    }
}

/// Converts Reflector's `PriceData.price` (scaled by `decimals`, USD-based
/// same as Lazer's [`to_cents`]) into whole cents, rounding to the nearest
/// cent rather than truncating — a floor bias would skew every divergence
/// comparison in one direction. `decimals` must be within
/// [`SEP40_DECIMALS_RANGE`] (guards the `10^(decimals - 2)` scaling from
/// overflow/underflow at the extremes); debug-asserted here so a caller
/// that forgets to bounds-check trips in tests rather than silently
/// producing a wrong price.
pub fn reflector_price_to_cents(price: i128, decimals: u32) -> i128 {
    debug_assert!(valid_sep40_decimals(decimals), "decimals out of SEP-40 range");
    let divisor = 10i128.pow(decimals - 2);
    let half = divisor / 2;
    if price >= 0 {
        (price + half) / divisor
    } else {
        -((-price + half) / divisor)
    }
}

/// Stellar's SEP-40 oracle interface
/// (https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0040.md),
/// copied verbatim rather than reimplemented — the pattern the ecosystem
/// uses for calling a third-party contract by known interface when
/// there's no local wasm to `contractimport!` against. Originally added
/// for Reflector Network; RedStone's Stellar SEP-40 wrapper contract
/// implements the exact same interface (confirmed live — see
/// `contracts/market`'s README section on both providers), so this is
/// generic to *any* SEP-40 oracle now, not Reflector-specific — hence the
/// module and client names, not `reflector`/`ReflectorPulseClient`.
///
/// Declared exactly once, here, for the whole workspace. A second,
/// independent declaration of a nominally-identical type would compile
/// fine but produce mutually-incompatible XDR, since Soroban's wire
/// encoding for a `contracttype` is structural (variant/field order), not
/// identity-based — this is precisely the trap `polaris-market`'s test
/// mock already avoided by reusing this module's types instead of
/// redeclaring them, before this crate existed to hold the canonical copy.
pub mod sep40 {
    use soroban_sdk::{contracttype, Address, Symbol};

    // The macro only needs the trait to generate `Sep40Client` — the
    // trait itself is never referenced by name elsewhere, hence `allow`.
    #[allow(dead_code)]
    #[soroban_sdk::contractclient(name = "Sep40Client")]
    pub trait Contract {
        fn lastprice(asset: Asset) -> Option<PriceData>;
        /// The print timestamped exactly `timestamp` (SEP-40 `price`), not the
        /// latest one — lets a settlement read the last resolution boundary
        /// at or before expiry instead of whatever arrived after it.
        fn price(asset: Asset, timestamp: u64) -> Option<PriceData>;
        fn decimals() -> u32;
        fn resolution() -> u32;
    }

    // Plain `#[contracttype]`, not `export = false` — `Asset` used to only
    // describe an *external* contract's call shape (Reflector/RedStone's
    // `lastprice`), where suppressing its own top-level spec entry seemed
    // right. It's since become a genuine field of `OracleFeedConfig`,
    // which *is* part of this contract's own public interface (an
    // `initialize` parameter) — `export = false` was found, live, to drop
    // the type's spec entry from the compiled wasm entirely, not just hide
    // it from "reachable from the public API" discovery, which broke every
    // spec-driven encoder (the `stellar` CLI's JSON arg parser, and
    // `@stellar/stellar-sdk`'s `contract.Spec.funcArgsToScVals` used by
    // `polaris-oracle`) with "Missing Entry Asset" the moment anything
    // tried to construct an `OracleFeedConfig` argument.
    #[contracttype]
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub enum Asset {
        Stellar(Address),
        Other(Symbol),
    }

    #[contracttype]
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct PriceData {
        pub price: i128,
        pub timestamp: u64,
    }
}

/// Settle-time corroborating-oracle settings, bundled into one struct
/// rather than four flat scalars — shared by both contracts' `initialize`,
/// and by every SEP-40 oracle leg they corroborate against (originally
/// Reflector-only; RedStone joined as a second, genuinely independent
/// SEP-40 source using the exact same shape — see `contracts/market`'s
/// README section for why one struct serves both). Required (not
/// `Option`) at the type level here; each contract's own `initialize`
/// decides whether *having* a given leg at all is mandatory.
#[derive(Clone, Debug, Eq, PartialEq)]
#[contracttype]
pub struct OracleFeedConfig {
    pub contract: soroban_sdk::Address,
    /// This system is XLM-only today (see the vault's fixed-`collateral`
    /// precedent for this same "one deliberate limitation, stated
    /// plainly" shape). Different SEP-40 providers key XLM under
    /// different `Asset` variants — Reflector under
    /// `Asset::Other(symbol_short!("XLM"))`, RedStone under
    /// `Asset::Stellar(<native XLM SAC address>)` (confirmed live against
    /// each provider's real contract) — so the config carries the whole
    /// variant to construct, not just a bare symbol.
    pub asset: sep40::Asset,
    pub max_staleness_secs: u64,
    /// Maximum accepted divergence between this oracle's price and the
    /// reference price, in basis points of the **lower of the two prices**
    /// (both in whole cents): `|reference - oracle| * 10_000 /
    /// min(|reference|, |oracle|)`, floored. Exactly `tolerance_bps` is
    /// accepted; `tolerance_bps + 1` is rejected. Using the lower price makes
    /// the bound symmetric (swapping the two prices gives the same result)
    /// and conservative (it never measures less than either single-price
    /// denominator would).
    pub tolerance_bps: u32,
}

/// Upper bound on any leg's `max_staleness_secs` (one day). Not a tuning
/// knob: the staleness comparison adds this to an oracle-supplied
/// `timestamp`, so an unbounded value could overflow `u64` and trap every
/// settle. Each contract's `initialize` rejects anything above this.
pub const MAX_STALENESS_SECS: u64 = 86_400;

/// What can go wrong verifying one corroborating oracle leg against a
/// reference price — deliberately generic, not per-provider: the caller
/// (each contract's `settle`/`record_price_checkpoint`) already knows
/// which leg it just checked, so it maps this to its own typed, per-leg
/// `Error` variant rather than this shared crate needing contract-specific
/// error numbering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OracleCheckError {
    Unavailable,
    Stale,
    DecimalsInvalid,
    /// The oracle's live `decimals()` no longer matches the value pinned
    /// at `initialize()` time. Not a hardening nicety — RedStone's own
    /// SEP-40 wrapper contract documents, on-chain, that its `decimals()`
    /// returns the *maximum precision across every asset it has
    /// registered*, not this asset's own precision, and can change if a
    /// higher-precision feed is added later. Silently trusting a fresh
    /// `decimals()` on every call would let an unrelated RedStone
    /// admin action silently corrupt this leg's cents conversion; pinning
    /// it at `initialize()` and failing closed on drift turns that into a
    /// safe, detected rejection instead.
    DecimalsChanged,
    /// The oracle's `price.timestamp` is further in the future than
    /// `MAX_FUTURE_SKEW_SECS` allows. Without this upper bound a
    /// future-dated price would pass the staleness check forever (its
    /// timestamp only ever looks "fresh"), so a compromised or buggy feed
    /// could pin a price that never expires.
    FutureDated,
    Divergent,
}

/// How far ahead of `now` a corroborating oracle's `price.timestamp` may be
/// before it's rejected as future-dated. Oracles stamp prices with their own
/// clock, which can legitimately run slightly ahead of the ledger's; 60s is
/// comfortably above that skew while still bounding how long a future-dated
/// price could otherwise stay "fresh" (see `OracleCheckError::FutureDated`).
pub const MAX_FUTURE_SKEW_SECS: u64 = 60;

/// Divergence between two prices in basis points of the lower one, floored —
/// see `OracleFeedConfig::tolerance_bps`. A zero price on either side has no
/// meaningful ratio and reports 100% (`10_000`).
fn divergence_bps(a_cents: i128, b_cents: i128) -> i128 {
    let denominator = core::cmp::min(a_cents.abs(), b_cents.abs());
    if denominator == 0 {
        return 10_000;
    }
    (a_cents - b_cents).abs() * 10_000 / denominator
}

/// Verifies one corroborating SEP-40 oracle leg against `reference_cents`
/// (the already-verified Lazer price) — the exact check
/// `contracts/market`'s `settle` has always done for its Reflector leg,
/// generalized so both contracts can run it once per configured leg
/// (Reflector, RedStone) instead of duplicating the block per provider
/// per contract.
pub fn verify_oracle_corroboration(
    env: &Env,
    cfg: &OracleFeedConfig,
    expected_decimals: u32,
    now: u64,
    reference_cents: i128,
) -> Result<(), OracleCheckError> {
    let client = sep40::Sep40Client::new(env, &cfg.contract);
    let price = client.lastprice(&cfg.asset).ok_or(OracleCheckError::Unavailable)?;
    // Saturating, not `+`: `price.timestamp` is oracle-supplied and can sit
    // near `u64::MAX`, which would otherwise trap the whole call.
    if price.timestamp.saturating_add(cfg.max_staleness_secs) < now {
        return Err(OracleCheckError::Stale);
    }
    if price.timestamp > now + MAX_FUTURE_SKEW_SECS {
        return Err(OracleCheckError::FutureDated);
    }
    let decimals = client.decimals();
    if !valid_sep40_decimals(decimals) {
        return Err(OracleCheckError::DecimalsInvalid);
    }
    if decimals != expected_decimals {
        return Err(OracleCheckError::DecimalsChanged);
    }
    let cents = reflector_price_to_cents(price.price, decimals);
    let divergence_bps = divergence_bps(reference_cents, cents);
    if divergence_bps > cfg.tolerance_bps as i128 {
        return Err(OracleCheckError::Divergent);
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;
    use soroban_sdk::{contract, contractimpl, symbol_short, testutils::Address as _, Address};

    const BASE: u32 = 100;
    const MIN: u32 = 30;
    const SEED: i128 = 1_000_000;

    #[test]
    fn fee_is_base_at_seed_supply() {
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, SEED), BASE);
    }

    #[test]
    fn fee_decays_toward_min_as_supply_grows() {
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, 2 * SEED), 65);
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, 10 * SEED), 37);
    }

    #[test]
    fn fee_is_base_when_supply_is_zero() {
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, 0), BASE);
    }

    #[test]
    fn fee_is_base_when_supply_is_negative() {
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, -5), BASE);
    }

    #[test]
    fn fee_clamps_to_base_below_seed_supply() {
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, SEED / 2), BASE);
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, 1), BASE);
    }

    #[test]
    fn fee_clamps_to_min_for_huge_supply() {
        assert_eq!(effective_fee_bps(BASE, MIN, SEED, i128::MAX), MIN);
        assert_eq!(effective_fee_bps(BASE, MIN, i128::MAX, i128::MAX), MIN);
    }

    #[test]
    fn fee_never_exceeds_u32_range() {
        // `min > base` is a misconfiguration; the empty range collapses to
        // `base` rather than producing an out-of-range or wrapped value.
        assert_eq!(effective_fee_bps(MIN, BASE, SEED, SEED), MIN);
        assert_eq!(effective_fee_bps(u32::MAX, 0, SEED, SEED), u32::MAX);
    }

    #[test]
    fn fee_never_traps_when_the_product_overflows() {
        assert_eq!(effective_fee_bps(100, 30, i128::MAX, i128::MAX), 30);
        assert_eq!(effective_fee_bps(100, 30, i128::MAX, 1), 100);
        assert_eq!(effective_fee_bps(1_000, 0, i128::MAX / 1_000, 1), 1_000);
        assert_eq!(effective_fee_bps(1_000, 0, i128::MAX / 1_000 + 1, i128::MAX), 0);
        assert_eq!(effective_fee_bps(31, 30, i128::MAX, 1), 31);
    }

    #[test]
    fn fee_curve_is_unchanged_for_realistic_inputs() {
        for (base, min) in [(100u32, 30u32), (1_000, 0), (100, 20), (50, 50), (0, 0)] {
            for seed in [1i128, 10_000, 10_000_000, 1_000_000_000_000_000_000] {
                for (num, den) in [(1i128, 1i128), (3, 2), (2, 1), (10, 1), (1_000_000, 1)] {
                    let supply = seed * num / den;
                    let expected = min as i128 + (base - min) as i128 * seed / supply;
                    assert_eq!(effective_fee_bps(base, min, seed, supply) as i128, expected);
                }
            }
        }
    }

    #[contract]
    struct FixedOracle;

    #[contractimpl]
    impl FixedOracle {
        pub fn set(env: Env, cents: i128) {
            env.storage().instance().set(&symbol_short!("px"), &cents);
        }
        pub fn lastprice(env: Env, _asset: sep40::Asset) -> Option<sep40::PriceData> {
            let price = env.storage().instance().get(&symbol_short!("px"))?;
            Some(sep40::PriceData {
                price,
                timestamp: 1_000,
            })
        }
        pub fn decimals(_env: Env) -> u32 {
            2
        }
    }

    fn corroborate(reference: i128, oracle: i128, tolerance_bps: u32) -> Result<(), OracleCheckError> {
        let env = Env::default();
        let contract = env.register(FixedOracle, ());
        FixedOracleClient::new(&env, &contract).set(&oracle);
        let cfg = OracleFeedConfig {
            contract,
            asset: sep40::Asset::Stellar(Address::generate(&env)),
            max_staleness_secs: 600,
            tolerance_bps,
        };
        verify_oracle_corroboration(&env, &cfg, 2, 1_000, reference)
    }

    #[test]
    fn divergence_boundary_is_the_same_in_both_directions() {
        // Lower price 10_000 cents, so one cent is exactly one bps.
        for tolerance in [1u32, 150, 1_000] {
            let at = 10_000 + tolerance as i128;
            assert_eq!(corroborate(at, 10_000, tolerance), Ok(()));
            assert_eq!(corroborate(10_000, at, tolerance), Ok(()));
            assert_eq!(corroborate(at + 1, 10_000, tolerance), Err(OracleCheckError::Divergent));
            assert_eq!(corroborate(10_000, at + 1, tolerance), Err(OracleCheckError::Divergent));
        }
    }

    #[test]
    fn divergence_is_symmetric_and_zero_is_divergent() {
        assert_eq!(divergence_bps(10_000, 9_853), 149);
        assert_eq!(divergence_bps(9_853, 10_000), 149);
        assert_eq!(corroborate(0, 100, 1_000), Err(OracleCheckError::Divergent));
        assert_eq!(corroborate(100, 0, 1_000), Err(OracleCheckError::Divergent));
    }
}

#[cfg(test)]
mod pool_growth_tests {
    use super::*;

    #[test]
    fn fresh_pool_has_no_growth() {
        let g = pool_growth(1_000, 1_000, 1_000);
        assert_eq!(g.invariant_liquidity, 1_000);
        assert_eq!(g.pool_value, 1_000);
        assert_eq!(g.fee_growth, 0);
        assert_eq!(g.price_effect, 0);
    }

    #[test]
    fn identity_holds_and_matches_naive_formula() {
        let g = pool_growth(1_500, 700, 1_000);
        assert_eq!(g.pool_value, 2 * 1_500 * 700 / (1_500 + 700));
        assert_eq!(g.pool_value, g.initial_liquidity + g.fee_growth + g.price_effect);
        assert!(g.price_effect <= 0);
    }

    #[test]
    fn product_near_i128_max_does_not_overflow() {
        // `pool_yes * pool_no` fits in i128, but `2 * product` would not.
        let a: i128 = 1 << 62;
        let b: i128 = (1 << 63) - 1;
        assert!(a.checked_mul(b).unwrap().checked_mul(2).is_none());
        let g = pool_growth(a, b, 1);
        assert!(g.pool_value > 0);
        assert!(g.pool_value <= g.invariant_liquidity);
    }
}
