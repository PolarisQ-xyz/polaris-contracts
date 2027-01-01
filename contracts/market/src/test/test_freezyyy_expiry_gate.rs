//! split()/merge() must be gated by expiry like buy()/sell() (#7).
use super::*;

#[test]
fn split_and_merge_work_before_expiry() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);
    client.merge(&user, &400);
}

#[test]
fn split_rejected_at_and_after_expiry() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    h.env.ledger().set_timestamp(h.expiry);
    assert_eq!(
        client.try_split(&user, &1_000),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
    h.env.ledger().set_timestamp(h.expiry + 1);
    assert_eq!(
        client.try_split(&user, &1_000),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
}

#[test]
fn merge_rejected_after_expiry() {
    let h = setup(1_000_000, 10_000);
    let user = Address::generate(&h.env);
    fund(&h, &user, 5_000);
    let client = PolarisMarketClient::new(&h.env, &h.market_id);
    client.split(&user, &1_000);
    h.env.ledger().set_timestamp(h.expiry);
    assert_eq!(
        client.try_merge(&user, &400),
        Err(Ok(Error::MarketExpiredAwaitingSettlement))
    );
}
