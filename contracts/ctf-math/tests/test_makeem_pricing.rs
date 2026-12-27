//! Direct tests for ctf-math's pure pricing/fee/conversion functions (#22).
//! `cpmm_sell_out` bounds are covered by test_valreb_sell_out_bounds.rs.

use polaris_ctf_math::*;

#[test]
fn cpmm_out_balanced_pool() {
    // k = 1_000_000; new_in = 2_000; new_out = 500; out = 500.
    assert_eq!(cpmm_out(1_000, 1_000, 1_000), 500);
}

#[test]
fn cpmm_out_zero_input_gives_zero() {
    assert_eq!(cpmm_out(1_000, 2_000, 0), 0);
}

#[test]
fn cpmm_out_floors_new_reserve_so_trader_gets_more_or_equal_remainder() {
    // k = 3_000; new_in = 1_002; new_out = floor(3000/1002) = 2; out = 1.
    assert_eq!(cpmm_out(1_000, 3, 2), 1);
}

#[test]
fn isqrt_small_values_and_perfect_squares() {
    assert_eq!(isqrt(0), 0);
    assert_eq!(isqrt(1), 1);
    assert_eq!(isqrt(2), 1);
    assert_eq!(isqrt(3), 1);
    assert_eq!(isqrt(4), 2);
    assert_eq!(isqrt(1_000_000), 1_000);
}

#[test]
fn isqrt_rounds_down_just_below_a_perfect_square() {
    assert_eq!(isqrt(999_999), 999);
    assert_eq!(isqrt(1_000_001), 1_000);
}

#[test]
fn isqrt_i128_max_does_not_overflow() {
    let r = isqrt(i128::MAX);
    assert!(r * r <= i128::MAX);
    assert!((r + 1).checked_mul(r + 1).is_none_or(|sq| sq > i128::MAX));
}

#[test]
fn apply_fee_rounds_fee_up() {
    assert_eq!(apply_fee(10_000, 30), 9_970);
    // 1 stroop at 1 bps: fee rounds up to 1, leaving nothing.
    assert_eq!(apply_fee(1, 1), 0);
}

#[test]
fn apply_fee_zero_amount_or_zero_fee() {
    assert_eq!(apply_fee(0, 30), 0);
    assert_eq!(apply_fee(10_000, 0), 10_000);
}

#[test]
fn effective_fee_at_seed_supply_is_base() {
    assert_eq!(effective_fee_bps(100, 10, 1_000, 1_000), 100);
}

#[test]
fn effective_fee_decays_with_supply() {
    // 10 + 90 * 1000 / 2000 = 55
    assert_eq!(effective_fee_bps(100, 10, 1_000, 2_000), 55);
}

#[test]
fn effective_fee_clamps() {
    assert_eq!(effective_fee_bps(100, 10, 1_000, 0), 100);
    assert_eq!(effective_fee_bps(100, 10, 1_000, -5), 100);
    // supply below the seed saturates at base
    assert_eq!(effective_fee_bps(100, 10, 1_000, 500), 100);
    // huge supply saturates at min
    assert_eq!(effective_fee_bps(100, 10, 1_000, 1_000_000_000_000_000), 10);
}

#[test]
fn to_cents_exponent_minus_two_is_identity() {
    assert_eq!(to_cents(150, -2), 150);
}

#[test]
fn to_cents_positive_scaling() {
    assert_eq!(to_cents(1, 0), 100);
    assert_eq!(to_cents(3, 2), 30_000);
}

#[test]
fn to_cents_rounds_half_away_from_zero() {
    assert_eq!(to_cents(4, -3), 0);
    assert_eq!(to_cents(5, -3), 1);
    assert_eq!(to_cents(-4, -3), 0);
    assert_eq!(to_cents(-5, -3), -1);
}

#[test]
fn to_cents_typical_pyth_price() {
    // 1.23456 * 10^8 raw at exponent -8 is $1.23456 -> 123 cents.
    assert_eq!(to_cents(123_456_000, -8), 123);
}

#[test]
fn reflector_decimals_two_is_identity() {
    assert_eq!(reflector_price_to_cents(12_345, 2), 12_345);
}

#[test]
fn reflector_rounds_half_away_from_zero() {
    // decimals 7 -> divisor 100_000, half 50_000
    assert_eq!(reflector_price_to_cents(49_999, 7), 0);
    assert_eq!(reflector_price_to_cents(50_000, 7), 1);
    assert_eq!(reflector_price_to_cents(-49_999, 7), 0);
    assert_eq!(reflector_price_to_cents(-50_000, 7), -1);
}

#[test]
fn reflector_decimals_30_upper_bound() {
    let one_cent = 10i128.pow(28);
    assert_eq!(reflector_price_to_cents(one_cent, 30), 1);
    assert_eq!(reflector_price_to_cents(0, 30), 0);
}

#[test]
fn sep40_decimals_bounds() {
    assert!(!valid_sep40_decimals(1));
    assert!(valid_sep40_decimals(2));
    assert!(valid_sep40_decimals(30));
    assert!(!valid_sep40_decimals(31));
}
