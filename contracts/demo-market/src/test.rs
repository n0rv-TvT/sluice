extern crate std;

use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig},
    token::{StellarAssetClient, TokenClient},
    Address, Env,
};

use crate::{MarketError, Reserves, ThinMarket, ThinMarketClient, PRICE_SCALE};

const UNIT: i128 = 10_000_000;

struct Setup<'a> {
    base: TokenClient<'a>,
    quote: TokenClient<'a>,
    market: ThinMarketClient<'a>,
    trader: Address,
}

/// A market seeded with 10 base and 10 quote: price 1.0. The trader holds
/// 1 000 of each.
fn setup() -> Setup<'static> {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.mock_all_auths();
    let base = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let quote = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let market = ThinMarketClient::new(
        &env,
        &env.register(ThinMarket, (&base.address(), &quote.address())),
    );
    let provider = Address::generate(&env);
    let trader = Address::generate(&env);
    for who in [&provider, &trader] {
        StellarAssetClient::new(&env, &base.address()).mint(who, &(1_000 * UNIT));
        StellarAssetClient::new(&env, &quote.address()).mint(who, &(1_000 * UNIT));
    }
    market.seed(&provider, &(10 * UNIT), &(10 * UNIT));
    Setup {
        base: TokenClient::new(&env, &base.address()),
        quote: TokenClient::new(&env, &quote.address()),
        market,
        trader,
    }
}

#[test]
fn seeded_market_prices_at_the_reserve_ratio() {
    let s = setup();
    assert_eq!(s.market.price(), PRICE_SCALE);
    assert_eq!(
        s.market.reserves(),
        Reserves {
            base: 10 * UNIT,
            quote: 10 * UNIT
        }
    );
    assert_eq!(s.base.balance(&s.market.address), 10 * UNIT);
}

#[test]
fn one_small_buy_moves_the_price_100x() {
    let s = setup();
    let bought = s.market.buy(&s.trader, &(90 * UNIT), &0);
    assert_eq!(bought, 9 * UNIT);
    assert_eq!(s.market.price(), 100 * PRICE_SCALE);
    assert_eq!(s.quote.balance(&s.trader), 910 * UNIT);
    assert_eq!(s.base.balance(&s.trader), 1_009 * UNIT);
}

#[test]
fn selling_brings_the_price_back_down() {
    let s = setup();
    let bought = s.market.buy(&s.trader, &(90 * UNIT), &0);
    let received = s.market.sell(&s.trader, &bought, &0);
    assert_eq!(received, 90 * UNIT);
    assert_eq!(s.market.price(), PRICE_SCALE);
}

#[test]
fn min_out_protects_the_trader() {
    let s = setup();
    let res = s.market.try_buy(&s.trader, &(90 * UNIT), &(10 * UNIT));
    assert_eq!(res, Err(Ok(MarketError::Slippage.into())));
    let res = s.market.try_sell(&s.trader, &UNIT, &(2 * UNIT));
    assert_eq!(res, Err(Ok(MarketError::Slippage.into())));
}

#[test]
fn seeds_only_once_and_rejects_empty_trades() {
    let s = setup();
    let res = s.market.try_seed(&s.trader, &UNIT, &UNIT);
    assert_eq!(res, Err(Ok(MarketError::AlreadySeeded.into())));
    assert_eq!(
        s.market.try_buy(&s.trader, &0, &0),
        Err(Ok(MarketError::InvalidAmount.into()))
    );
}

#[test]
fn unseeded_market_has_no_price() {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let a = Address::generate(&env);
    let b = Address::generate(&env);
    let market = ThinMarketClient::new(&env, &env.register(ThinMarket, (&a, &b)));
    assert_eq!(market.try_price(), Err(Ok(MarketError::NotSeeded.into())));
}
