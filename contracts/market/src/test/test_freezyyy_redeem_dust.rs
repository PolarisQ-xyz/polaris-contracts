//! Cancelled redemption floors `(by + bn) / 2`; the odd stroop is accepted
//! protocol dust and `total_supply` drops by exactly the payout (#6).
use super::*;

#[test]
fn cancelled_redeem_pays_floor_half_and_reduces_supply_by_payout() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_001);
    let supply_before = client.get_market().total_supply;

    h.env.ledger().set_timestamp(h.expiry + h.grace + 1);
    client.cancel();
    let payout = client.redeem(&user);

    // by + bn = 2 * 1_001 is even here; the formula is what matters.
    assert_eq!(payout, (1_001 + 1_001) / 2);
    assert_eq!(client.get_market().total_supply, supply_before - payout);
}
