#![cfg(test)]

use super::pool_value_from;

#[test]
fn pool_value_matches_old_formula_where_it_did_not_overflow() {
    for (y, n) in [
        (1_i128, 1_i128),
        (3, 7),
        (1_000_000, 2_500_000),
        (10_i128.pow(15), 3 * 10_i128.pow(15)),
    ] {
        assert_eq!(pool_value_from(y * n, y + n), 2 * (y * n) / (y + n));
    }
}

#[test]
fn pool_value_does_not_overflow_when_product_is_just_above_half_of_i128_max() {
    // 2^63 * 2^63 = 2^126 > i128::MAX / 2, so `2 * product` would trap,
    // but the product itself fits in i128.
    let y: i128 = 1 << 63;
    let n: i128 = 1 << 63;
    let product = y * n;
    assert!(product > i128::MAX / 2);
    assert_eq!(pool_value_from(product, y + n), 1_i128 << 63);
}
