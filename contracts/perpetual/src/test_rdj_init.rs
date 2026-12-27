#![cfg(test)]
extern crate std;

use super::*;
use soroban_sdk::testutils::{Address as _, Ledger};
use soroban_sdk::{token, Address, Env};

const FEED_ID: u32 = 100;
const REFLECTOR_DECIMALS: u32 = 14;
const REFLECTOR_RESOLUTION_SECS: u32 = 300;
const STALENESS_SECS: u64 = 600;
const TOLERANCE_BPS: u32 = 150;

/// Minimal SEP-40 mock (same surface as `test.rs`'s `mock_sep40`, which is
/// private to that module). Defaults: decimals 14, resolution 300s, no price.
mod mock_sep40 {
    use polaris_ctf_math::sep40::{Asset, PriceData};
    use soroban_sdk::{contract, contractimpl, symbol_short, Env, Map};

    const PRICES_KEY: soroban_sdk::Symbol = symbol_short!("px");
    const DECIMALS_KEY: soroban_sdk::Symbol = symbol_short!("dec");

    #[contract]
    pub struct MockSep40;

    #[contractimpl]
    impl MockSep40 {
        pub fn set_price(env: Env, asset: Asset, price: i128, timestamp: u64) {
            let mut prices = Self::prices(&env);
            prices.set(asset, (price, timestamp));
            env.storage().instance().set(&PRICES_KEY, &prices);
        }

        pub fn set_decimals(env: Env, decimals: u32) {
            env.storage().instance().set(&DECIMALS_KEY, &decimals);
        }

        pub fn lastprice(env: Env, asset: Asset) -> Option<PriceData> {
            Self::prices(&env)
                .get(asset)
                .map(|(price, timestamp)| PriceData { price, timestamp })
        }

        pub fn decimals(env: Env) -> u32 {
            env.storage()
                .instance()
                .get(&DECIMALS_KEY)
                .unwrap_or(super::REFLECTOR_DECIMALS)
        }

        pub fn resolution(_env: Env) -> u32 {
            super::REFLECTOR_RESOLUTION_SECS
        }

        fn prices(env: &Env) -> Map<Asset, (i128, u64)> {
            env.storage()
                .instance()
                .get(&PRICES_KEY)
                .unwrap_or_else(|| Map::new(env))
        }
    }
}

mod mock_lazer {
    use soroban_sdk::{contract, contractimpl, Bytes, Env};

    #[contract]
    pub struct MockLazer;

    #[contractimpl]
    impl MockLazer {
        pub fn verify_update(_env: Env, data: Bytes) -> Bytes {
            data
        }
    }
}

struct Ctx {
    env: Env,
    admin: Address,
    treasury: Address,
    token_id: Address,
    lazer_id: Address,
    reflector_id: Address,
    redstone_id: Address,
}

fn ctx() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let treasury = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    token::StellarAssetClient::new(&env, &token_id).mint(&admin, &1_000_000);
    let lazer_id = env.register(mock_lazer::MockLazer, ());
    let reflector_id = env.register(mock_sep40::MockSep40, ());
    let redstone_id = env.register(mock_sep40::MockSep40, ());
    Ctx {
        env,
        admin,
        treasury,
        token_id,
        lazer_id,
        reflector_id,
        redstone_id,
    }
}

fn oracle(c: &Ctx) -> PriceOracleConfig {
    PriceOracleConfig {
        lazer_contract: c.lazer_id.clone(),
        feed_id: FEED_ID,
        reflector: OracleFeedConfig {
            contract: c.reflector_id.clone(),
            asset: polaris_ctf_math::sep40::Asset::Other(soroban_sdk::Symbol::new(&c.env, "XLM")),
            max_staleness_secs: STALENESS_SECS,
            tolerance_bps: TOLERANCE_BPS,
        },
        reflector_decimals_at_init: 0,
        redstone: OracleFeedConfig {
            contract: c.redstone_id.clone(),
            asset: polaris_ctf_math::sep40::Asset::Stellar(c.redstone_id.clone()),
            max_staleness_secs: STALENESS_SECS,
            tolerance_bps: TOLERANCE_BPS,
        },
        redstone_decimals_at_init: 0,
    }
}

/// Seed a price on one oracle leg so init gets past its price-availability check.
fn seed_price(c: &Ctx, contract: &Address, asset: &polaris_ctf_math::sep40::Asset) {
    let price = 1_000i128 * 10i128.pow(REFLECTOR_DECIMALS - 2);
    mock_sep40::MockSep40Client::new(&c.env, contract).set_price(asset, &price, &c.env.ledger().timestamp());
}

/// Fresh, uninitialized perpetual per call so each case is independent.
fn try_init(
    c: &Ctx,
    base: u32,
    min: u32,
    liquidity: i128,
    price_oracle: Option<PriceOracleConfig>,
) -> Result<Result<(), soroban_sdk::ConversionError>, Result<Error, soroban_sdk::InvokeError>> {
    let id = c.env.register(PolarisPerpetual, ());
    PolarisPerpetualClient::new(&c.env, &id).try_initialize(
        &c.admin,
        &c.token_id,
        &base,
        &min,
        &c.treasury,
        &liquidity,
        &price_oracle,
    )
}

#[test]
fn init_rejects_bad_fee_and_liquidity_params() {
    let c = ctx();
    assert_eq!(
        try_init(&c, MAX_FEE_BPS + 1, 20, 10_000, None),
        Err(Ok(Error::InvalidFeeBps)),
        "base fee above MAX_FEE_BPS"
    );
    assert_eq!(
        try_init(&c, 100, 101, 10_000, None),
        Err(Ok(Error::InvalidFeeBps)),
        "min fee above base fee"
    );
    assert_eq!(
        try_init(&c, 100, 20, 0, None),
        Err(Ok(Error::InvalidLiquidity)),
        "empty pool"
    );
    assert_eq!(
        try_init(&c, 100, 20, -1, None),
        Err(Ok(Error::InvalidLiquidity)),
        "negative liquidity"
    );
    // The boundary itself is accepted.
    assert!(try_init(&c, MAX_FEE_BPS, MAX_FEE_BPS, 10_000, None).is_ok());
}

#[test]
fn init_rejects_feed_id_zero() {
    let c = ctx();
    let mut o = oracle(&c);
    o.feed_id = 0;
    assert_eq!(try_init(&c, 100, 20, 10_000, Some(o)), Err(Ok(Error::InvalidFeedId)));
}

#[test]
fn init_rejects_a_bad_reflector_leg() {
    let c = ctx();

    // Staleness window narrower than the oracle's own resolution.
    let mut o = oracle(&c);
    o.reflector.max_staleness_secs = (REFLECTOR_RESOLUTION_SECS - 1) as u64;
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(o)),
        Err(Ok(Error::InvalidReflectorConfig))
    );

    // Tolerance 0 and tolerance above the cap.
    let mut o = oracle(&c);
    o.reflector.tolerance_bps = 0;
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(o)),
        Err(Ok(Error::InvalidReflectorConfig))
    );
    let mut o = oracle(&c);
    o.reflector.tolerance_bps = MAX_TOLERANCE_BPS + 1;
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(o)),
        Err(Ok(Error::InvalidReflectorConfig))
    );

    // Decimals outside [2, 30], both ends.
    let reflector = mock_sep40::MockSep40Client::new(&c.env, &c.reflector_id);
    reflector.set_decimals(&1u32);
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(oracle(&c))),
        Err(Ok(Error::ReflectorDecimalsOutOfRange))
    );
    reflector.set_decimals(&31u32);
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(oracle(&c))),
        Err(Ok(Error::ReflectorDecimalsOutOfRange))
    );
    reflector.set_decimals(&REFLECTOR_DECIMALS);

    // No price for the configured asset.
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(oracle(&c))),
        Err(Ok(Error::ReflectorPriceUnavailable))
    );
}

#[test]
fn init_rejects_a_bad_redstone_leg() {
    let c = ctx();
    let o = oracle(&c);
    // Reflector leg is valid and priced, so only the RedStone leg can fail.
    seed_price(&c, &c.reflector_id, &o.reflector.asset);

    let mut bad = oracle(&c);
    bad.redstone.max_staleness_secs = (REFLECTOR_RESOLUTION_SECS - 1) as u64;
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(bad)),
        Err(Ok(Error::InvalidRedstoneConfig))
    );

    let mut bad = oracle(&c);
    bad.redstone.tolerance_bps = 0;
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(bad)),
        Err(Ok(Error::InvalidRedstoneConfig))
    );
    let mut bad = oracle(&c);
    bad.redstone.tolerance_bps = MAX_TOLERANCE_BPS + 1;
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(bad)),
        Err(Ok(Error::InvalidRedstoneConfig))
    );

    let redstone = mock_sep40::MockSep40Client::new(&c.env, &c.redstone_id);
    redstone.set_decimals(&1u32);
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(oracle(&c))),
        Err(Ok(Error::RedstoneDecimalsOutOfRange))
    );
    redstone.set_decimals(&31u32);
    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(oracle(&c))),
        Err(Ok(Error::RedstoneDecimalsOutOfRange))
    );
    redstone.set_decimals(&REFLECTOR_DECIMALS);

    assert_eq!(
        try_init(&c, 100, 20, 10_000, Some(oracle(&c))),
        Err(Ok(Error::RedstonePriceUnavailable))
    );

    // With both legs valid and priced, the same config is accepted.
    seed_price(&c, &c.redstone_id, &o.redstone.asset);
    assert!(try_init(&c, 100, 20, 10_000, Some(oracle(&c))).is_ok());
}
