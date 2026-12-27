use polaris_ctf_math::cpmm_sell_out;

#[test]
fn sell_out_works_at_xlm_total_supply_scale() {
    let r: i128 = 500_000_000_000_000_000; // ~5e17 stroops
    let out = cpmm_sell_out(r, r, r / 10);
    assert!(out > 0 && out < r);
}

#[test]
fn sell_out_works_just_under_the_s_squared_bound() {
    // s = 3e19 / ... keep s ~ 1.2e19 so s*s ~ 1.44e38 < i128::MAX (~1.7e38).
    let r: i128 = 4_000_000_000_000_000_000;
    let out = cpmm_sell_out(r, r, r / 10);
    assert!(out > 0 && out < r);
}

#[test]
#[should_panic]
fn sell_out_traps_cleanly_beyond_the_bound() {
    // s = 3e19, s*s = 9e38 > i128::MAX, must revert rather than wrap.
    let r: i128 = 10_000_000_000_000_000_000;
    cpmm_sell_out(r, r, r);
}
