# #32 — Formal verification / property-fuzzing roadmap for the AMM math

Status: **evaluation note only.** No verification harness is added here, and no
tool is adopted. This records what exists today, what each candidate tool
would need, the invariants worth stating, and a recommended order of work.
Nothing below was executed; the tool claims are from reading the code and
should be confirmed by a spike before any commitment.

## 1. What exists today

- `contracts/ctf-math/src/lib.rs` is `#![no_std]` and depends on
  `soroban-sdk`. Its pricing core is pure (no `Env`, no storage) except for the
  `sep40` client and `verify_oracle_corroboration`:
  - `cpmm_out(reserve_in, reserve_out, effective_in)`
  - `cpmm_sell_out(reserve_in, reserve_out, effective_in)`
  - `apply_fee(amount, fee_bps)`
  - `effective_fee_bps(...)`, `isqrt(n)`, `to_cents(...)`, `reflector_price_to_cents(...)`
- `contracts/market/` already uses **`proptest = "1"`** (`src/proptest.rs`) for a
  random trade-sequence solvency harness. That is the existing convention for
  property testing in this repo.
- `fuzz/` is a `cargo-fuzz` crate, but it targets `smart-wallet` encoding
  helpers only. Nothing fuzzes `ctf-math` yet.
- No Kani configuration exists anywhere in the workspace.

## 2. Candidate tools

| Tool | Strength here | Cost / risk |
|---|---|---|
| **proptest** (already a dependency pattern) | Lowest friction. Runs under `cargo test`, shrinks failing cases, and fits the existing `market` harness. Checks random inputs, not all inputs. | Not a proof. Coverage depends on generator design. |
| **cargo-fuzz** | Good at finding overflow/panic paths with coverage-guided inputs. | Needs a fuzz target for `ctf-math`, which does not exist. Same "not a proof" limit. |
| **Kani** (bounded model checking) | The only candidate that can prove a property for *all* inputs in a bounded integer domain, including overflow freedom under `overflow-checks`. | Harnesses must be `#[kani::proof]` functions. The crate's `soroban-sdk` dependency is heavy and unlikely to be needed by the pure functions. Unbounded `i128` arithmetic is expensive for the solver. |

### Answer to open question 1: does Kani handle the `no_std` Soroban code?

Not as-is, and it should not have to. The pricing functions are pure and only
need `core`, so Kani should be pointed at them directly. The clean route is
to keep the math in `ctf-math` and verify it from a small harness crate (or
a `cfg(kani)` module) that imports only the pure functions. The `sep40` and
`soroban-sdk`-dependent items would be excluded from that build. Extracting
the math into a separate pure crate would be a larger change, and it is only
worth doing if the harness-crate route fails in a spike. **Unverified:** the
spike must confirm that `cargo kani` builds `polaris-ctf-math` with the
soroban dependency present.

## 3. Invariants worth stating

These go beyond the hand audit in #16. They are the properties a property
test or proof would check on every input in the stated domain.

1. **Overflow freedom.** For inputs within the documented reserve bounds, no
   intermediate in `cpmm_out`, `cpmm_sell_out`, or `apply_fee` overflows `i128`.
   Current code computes `reserve_in * reserve_out`, `s * s`, and
   `amount * fee_bps` directly, so this property needs an explicit domain
   bound to be provable. Choosing that bound is the first decision.
2. **Fee bounds.** `0 <= apply_fee(a, f) <= a` for `a >= 0` and `f <= 10_000`,
   and the fee charged is `>= ceil(a * f / 10_000)`.
3. **Output bounds.** `0 <= cpmm_out(...) <= reserve_out`, and
   `0 <= cpmm_sell_out(...) <= reserve_out` for `effective_in >= 0`.
4. **Monotonicity.** For a fixed pool, `cpmm_out` is non-decreasing in
   `effective_in`, and `cpmm_sell_out` is non-decreasing in `effective_in`.
5. **Invariant non-decrease under rounding.** After a buy, the pool product
   `new_reserve_in * new_reserve_out` is `>= k` or the rounding direction is
   documented as the pool's favor. This is the property the `apply_fee` comment
   claims to protect.
6. **Sell solvency.** `cpmm_sell_out` never pays out more collateral than the
   pool can cover (`<= reserve_out`), and returns `0` for `effective_in == 0`.

### A rounding direction to check first

Reading `cpmm_out` suggests the trader can receive slightly *more* than the
exact constant-product output. The pool's new out-reserve is
`floor(k / new_in)`, so the payout `reserve_out - floor(k / new_in)` is
rounded up, which favors the trader. For example, with `k = 1000`,
`reserve_in = 10`, `reserve_out = 100`, and `effective_in = 3`, the exact
output is `23.08` and the function returns `24`.

This is an observation from reading, not a test result. It contradicts the
"rounds in the pool's favor" reasoning in the `apply_fee` doc comment.
**Property 5 is the first thing a proptest should check.** If confirmed, the
fix is a separate change with its own audit note, not part of this issue.

## 4. Recommended order

1. **Proptest first.** Add a `ctf-math` property module covering invariants
   2–6 using generators bounded by a stated reserve domain. This reuses the
   existing `market` convention and needs no new tooling.
2. **Cargo-fuzz target second.** Add a `ctf-math` target to `fuzz/` for
   overflow and panic discovery on `isqrt` and `cpmm_sell_out`, where the
   Newton iteration and discriminant clamp are the most fragile parts.
3. **Kani spike last, time-boxed.** Build one harness for `apply_fee` (the
   smallest function) to confirm the toolchain works with the crate layout.
   Extend to `cpmm_out` and `cpmm_sell_out` only if the spike passes and the
   reserve domain from step 1 is agreed.

## 5. Out of scope

- Proving the `sep40` oracle client or `reflector_price_to_cents`. These
  depend on external contract behavior, not pure math.
- Replacing the independent audit in #16. Formal checks here complement it.
