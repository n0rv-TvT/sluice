//! The YieldBlox replay, in tests: the same oracle attack on a pool without
//! a breaker and on a pool behind Sluice.

extern crate std;

use sluice_breaker::{Breaker, BreakerClient, ClaimStatus, Limit};
use sluice_demo_market::{ThinMarket, ThinMarketClient};
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger},
    token::{StellarAssetClient, TokenClient},
    Address, Env,
};

use crate::{DemoLending, DemoLendingClient, PoolError, PRICE_SCALE};

const UNIT: i128 = 10_000_000;
const START: u64 = 1_000_000;
const HOLD: u64 = 86_400;

struct World<'a> {
    env: Env,
    xlm: TokenClient<'a>,
    thin: StellarAssetClient<'a>,
    market: ThinMarketClient<'a>,
    breaker: BreakerClient<'a>,
    /// No breaker: pays borrowers directly.
    open: DemoLendingClient<'a>,
    /// Pays every loan and withdrawal through Sluice.
    guarded: DemoLendingClient<'a>,
    guardian: Address,
    lender: Address,
    attacker: Address,
}

/// Two identical pools, each with 4 000 supplied and a 75 % LTV, priced by
/// a market holding 10 THIN and 10 XLM (price 1.0). The guarded pool may pay
/// out 10 % of its liquidity per hour. The attacker holds 150 THIN, bought
/// at the fair price, and 200 XLM.
fn world() -> World<'static> {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.mock_all_auths();
    env.ledger().set_timestamp(START);

    let admin = Address::generate(&env);
    let guardian = Address::generate(&env);
    let lender = Address::generate(&env);
    let attacker = Address::generate(&env);
    let maker = Address::generate(&env);

    let xlm_id = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    let thin_id = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    let xlm_admin = StellarAssetClient::new(&env, &xlm_id);
    let thin = StellarAssetClient::new(&env, &thin_id);

    let market = ThinMarketClient::new(&env, &env.register(ThinMarket, (&thin_id, &xlm_id)));
    thin.mint(&maker, &(10 * UNIT));
    xlm_admin.mint(&maker, &(10 * UNIT));
    market.seed(&maker, &(10 * UNIT), &(10 * UNIT));

    let breaker = BreakerClient::new(&env, &env.register(Breaker, (&admin, &guardian)));
    let pool = |guard: Option<Address>| {
        DemoLendingClient::new(
            &env,
            &env.register(
                DemoLending,
                (&thin_id, &xlm_id, &market.address, guard, 7_500_u32),
            ),
        )
    };
    let open = pool(None);
    let guarded = pool(Some(breaker.address.clone()));
    breaker.set_protected(&guarded.address, &true);
    breaker.set_limit(
        &guarded.address,
        &xlm_id,
        &Limit {
            max_bps: 1_000,
            min_allowance: 50 * UNIT,
            window: 3_600,
            hold_period: HOLD,
            cooldown: 3_600,
        },
    );

    xlm_admin.mint(&lender, &(8_000 * UNIT));
    open.supply(&lender, &(4_000 * UNIT));
    guarded.supply(&lender, &(4_000 * UNIT));
    thin.mint(&attacker, &(150 * UNIT));
    xlm_admin.mint(&attacker, &(200 * UNIT));

    World {
        xlm: TokenClient::new(&env, &xlm_id),
        env,
        thin,
        market,
        breaker,
        open,
        guarded,
        guardian,
        lender,
        attacker,
    }
}

impl World<'_> {
    /// The attack's first step: one small buy in the thin market.
    fn pump(&self) {
        self.market.buy(&self.attacker, &(90 * UNIT), &0);
    }
}

#[test]
fn at_the_fair_price_collateral_limits_borrowing() {
    let w = world();
    w.open.deposit_collateral(&w.attacker, &(60 * UNIT));
    assert_eq!(w.open.price(), PRICE_SCALE);
    assert_eq!(w.open.collateral_value(&w.attacker), 60 * UNIT);
    assert_eq!(w.open.borrow_limit(&w.attacker), 45 * UNIT);
    assert_eq!(
        w.open.try_borrow(&w.attacker, &w.attacker, &(46 * UNIT)),
        Err(Ok(PoolError::InsufficientCollateral.into()))
    );
    assert_eq!(w.open.borrow(&w.attacker, &w.attacker, &(45 * UNIT)), None);
    assert_eq!(w.open.debt(&w.attacker), 45 * UNIT);
}

#[test]
fn one_90_xlm_trade_makes_60_thin_worth_6000_xlm() {
    let w = world();
    w.pump();
    assert_eq!(w.open.price(), 100 * PRICE_SCALE);
    w.open.deposit_collateral(&w.attacker, &(60 * UNIT));
    assert_eq!(w.open.collateral_value(&w.attacker), 6_000 * UNIT);
    assert_eq!(w.open.borrow_limit(&w.attacker), 4_500 * UNIT);
}

#[test]
fn the_attack_drains_the_pool_without_a_breaker() {
    let w = world();
    let before = w.xlm.balance(&w.attacker);
    w.pump();
    w.open.deposit_collateral(&w.attacker, &(60 * UNIT));
    assert_eq!(
        w.open.borrow(&w.attacker, &w.attacker, &(4_000 * UNIT)),
        None
    );

    assert_eq!(w.xlm.balance(&w.open.address), 0);
    // Spent 90 on the pump, walked away with the whole pool.
    assert_eq!(w.xlm.balance(&w.attacker) - before, 3_910 * UNIT);
    // The lender's 4 000 is gone.
    assert_eq!(
        w.open.try_withdraw(&w.lender, &w.lender, &UNIT),
        Err(Ok(PoolError::InsufficientLiquidity.into()))
    );
}

#[test]
fn sluice_caps_the_same_attack_and_the_rest_goes_back() {
    let w = world();
    let before = w.xlm.balance(&w.attacker);
    w.pump();
    w.guarded.deposit_collateral(&w.attacker, &(60 * UNIT));

    // Inside the allowance (10 % of 4 000): paid.
    assert_eq!(
        w.guarded.borrow(&w.attacker, &w.attacker, &(400 * UNIT)),
        None
    );
    // The rest: held, and the breaker trips.
    let held = w
        .guarded
        .borrow(&w.attacker, &w.attacker, &(3_600 * UNIT))
        .expect("held");
    assert!(
        w.breaker
            .status(&w.guarded.address, &w.xlm.address)
            .tripped_until
            > START
    );
    assert_eq!(w.xlm.balance(&w.attacker) - before, 310 * UNIT); // 400 - 90

    // The guardian freezes the claim; the admin sends it back to the pool.
    w.breaker.freeze(&w.guardian, &held);
    assert_eq!(
        w.breaker.get_claim(&held).unwrap().status,
        ClaimStatus::Frozen
    );
    w.env.ledger().set_timestamp(START + HOLD + 1);
    assert!(w.breaker.try_claim(&held).is_err());
    w.breaker.refund(&held);

    assert_eq!(w.xlm.balance(&w.guarded.address), 3_600 * UNIT);
    assert_eq!(w.xlm.balance(&w.attacker) - before, 310 * UNIT);
    // Lenders lost 10 %, not everything.
    assert_eq!(
        w.guarded.withdraw(&w.lender, &w.lender, &(100 * UNIT)),
        None
    );
}

#[test]
fn taking_the_whole_pool_in_one_borrow_gets_nothing() {
    let w = world();
    w.pump();
    w.guarded.deposit_collateral(&w.attacker, &(60 * UNIT));
    let before = w.xlm.balance(&w.attacker);
    assert!(w
        .guarded
        .borrow(&w.attacker, &w.attacker, &(4_000 * UNIT))
        .is_some());
    assert_eq!(w.xlm.balance(&w.attacker), before);
    assert_eq!(w.breaker.escrowed(&w.xlm.address), 4_000 * UNIT);
}

#[test]
fn honest_borrowers_and_lenders_are_paid_at_once() {
    let w = world();
    let borrower = Address::generate(&w.env);
    w.thin.mint(&borrower, &(100 * UNIT));
    w.guarded.deposit_collateral(&borrower, &(100 * UNIT));
    assert_eq!(w.guarded.borrow(&borrower, &borrower, &(50 * UNIT)), None);
    assert_eq!(w.xlm.balance(&borrower), 50 * UNIT);
    assert_eq!(
        w.guarded.withdraw(&w.lender, &w.lender, &(100 * UNIT)),
        None
    );
    assert_eq!(w.guarded.supplied(&w.lender), 3_900 * UNIT);
}

#[test]
fn lenders_cannot_take_more_than_they_supplied() {
    let w = world();
    assert_eq!(
        w.guarded
            .try_withdraw(&w.lender, &w.lender, &(4_001 * UNIT)),
        Err(Ok(PoolError::InsufficientSupply.into()))
    );
    assert_eq!(
        w.guarded.try_withdraw(&w.attacker, &w.attacker, &UNIT),
        Err(Ok(PoolError::InsufficientSupply.into()))
    );
}

#[test]
fn borrowing_needs_the_borrowers_signature() {
    let w = world();
    w.guarded.deposit_collateral(&w.attacker, &(60 * UNIT));
    w.env.set_auths(&[]);
    assert!(w
        .guarded
        .try_borrow(&w.attacker, &w.attacker, &UNIT)
        .is_err());
}

#[test]
fn rejects_zero_amounts() {
    let w = world();
    assert_eq!(
        w.guarded.try_supply(&w.lender, &0),
        Err(Ok(PoolError::InvalidAmount.into()))
    );
    assert_eq!(
        w.guarded.try_borrow(&w.attacker, &w.attacker, &-1),
        Err(Ok(PoolError::InvalidAmount.into()))
    );
}
