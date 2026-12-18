use soroban_sdk::{testutils::Address as _, Address};

use super::setup::{limit_10pct, Setup, START, UNIT};
use crate::{ClaimStatus, Error, Limit};

#[test]
fn outflow_within_allowance_is_paid_at_once() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();

    assert_eq!(s.outflow(&alice, 60 * UNIT), None);

    assert_eq!(s.token.balance(&alice), 60 * UNIT);
    assert_eq!(s.token.balance(&s.breaker.address), 0);
    let status = s.breaker.status(&s.protocol, &s.token.address);
    assert_eq!(status.allowance, 100 * UNIT); // 10 % of 1 000
    assert_eq!(status.used, 60 * UNIT);
    assert_eq!(status.remaining, 40 * UNIT);
    assert_eq!(status.tripped_until, 0);
    assert_eq!(status.escrowed, 0);
}

#[test]
fn outflow_that_exactly_fills_the_allowance_is_paid() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    assert_eq!(s.outflow(&alice, 100 * UNIT), None);
    assert_eq!(s.breaker.status(&s.protocol, &s.token.address).remaining, 0);
}

#[test]
fn outflow_over_allowance_is_held_and_trips() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    let bob = s.user();
    s.outflow(&alice, 60 * UNIT);

    let id = s.outflow(&bob, 50 * UNIT).expect("held");

    assert_eq!(id, 1);
    assert_eq!(s.token.balance(&bob), 0);
    assert_eq!(s.token.balance(&s.breaker.address), 50 * UNIT);
    assert_eq!(s.breaker.escrowed(&s.token.address), 50 * UNIT);
    let claim = s.breaker.get_claim(&id).unwrap();
    assert_eq!(claim.protocol, s.protocol);
    assert_eq!(claim.token, s.token.address);
    assert_eq!(claim.to, bob);
    assert_eq!(claim.amount, 50 * UNIT);
    assert_eq!(claim.created_at, START);
    assert_eq!(claim.release_at, START + 86_400);
    assert_eq!(claim.status, ClaimStatus::Held);

    let status = s.breaker.status(&s.protocol, &s.token.address);
    assert_eq!(status.tripped_until, START + 3_600);
    assert_eq!(status.remaining, 0);
    // A held outflow does not count as sent.
    assert_eq!(status.used, 60 * UNIT);
}

#[test]
fn single_outflow_larger_than_allowance_is_held_whole() {
    // The exploit case: one transaction tries to take everything.
    let s = Setup::new(1_000 * UNIT);
    let attacker = s.user();
    assert_eq!(s.outflow(&attacker, 1_000 * UNIT), Some(1));
    assert_eq!(s.token.balance(&attacker), 0);
    assert_eq!(s.breaker.escrowed(&s.token.address), 1_000 * UNIT);
}

#[test]
fn tripped_breaker_holds_even_small_outflows() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 200 * UNIT); // held, trips

    assert_eq!(s.outflow(&alice, UNIT), Some(2));
    assert_eq!(s.token.balance(&alice), 0);
}

#[test]
fn trip_ends_after_cooldown() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 200 * UNIT); // held, trips until START + 3600

    s.advance(3_599);
    assert!(s.outflow(&alice, UNIT).is_some());

    s.advance(1);
    assert_eq!(s.outflow(&alice, UNIT), None);
}

#[test]
fn cooldown_zero_holds_but_does_not_trip() {
    let s = Setup::new(1_000 * UNIT);
    s.set_limit(&Limit {
        cooldown: 0,
        ..limit_10pct()
    });
    let alice = s.user();

    assert!(s.outflow(&alice, 200 * UNIT).is_some());
    assert_eq!(
        s.breaker
            .status(&s.protocol, &s.token.address)
            .tripped_until,
        0
    );
    assert_eq!(s.outflow(&alice, 10 * UNIT), None);
}

#[test]
fn outflow_stays_counted_for_a_full_window() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 100 * UNIT);

    // One second before a full window has passed, the allowance is still used.
    s.advance(3_599);
    assert_eq!(
        s.breaker.status(&s.protocol, &s.token.address).used,
        100 * UNIT
    );
    assert!(s.outflow(&alice, UNIT).is_some());
}

#[test]
fn allowance_comes_back_after_the_window() {
    let s = Setup::new(1_000 * UNIT);
    s.set_limit(&Limit {
        cooldown: 0,
        ..limit_10pct()
    });
    let alice = s.user();
    s.outflow(&alice, 100 * UNIT);

    // Window plus two bucket widths (300 s each) is always enough.
    s.advance(3_600 + 600);
    let status = s.breaker.status(&s.protocol, &s.token.address);
    assert_eq!(status.used, 0);
    assert_eq!(status.allowance, 90 * UNIT); // 10 % of the 900 left
    assert_eq!(s.outflow(&alice, 90 * UNIT), None);
}

#[test]
fn spreading_outflows_over_time_cannot_beat_the_window() {
    // An attacker taking a little every few minutes is still capped per window.
    let s = Setup::new(1_000 * UNIT);
    s.set_limit(&Limit {
        cooldown: 0,
        ..limit_10pct()
    });
    let attacker = s.user();
    let mut sent = 0;
    for _ in 0..12 {
        if s.outflow(&attacker, 10 * UNIT).is_none() {
            sent += 10 * UNIT;
        }
        s.advance(299); // 12 * 299 s < one hour
    }
    assert_eq!(sent, 100 * UNIT);
    assert_eq!(s.token.balance(&attacker), 100 * UNIT);
}

#[test]
fn floor_applies_when_liquidity_is_small() {
    let s = Setup::new(100 * UNIT); // 10 % would be 10
    let alice = s.user();
    assert_eq!(
        s.breaker.status(&s.protocol, &s.token.address).allowance,
        50 * UNIT
    );
    assert_eq!(s.outflow(&alice, 50 * UNIT), None);
    assert!(s.outflow(&alice, UNIT).is_some());
}

#[test]
fn allowance_is_based_on_liquidity_before_the_window() {
    // After 60 left, the protocol holds 940, but the allowance stays 10 % of
    // the 1 000 it held when the window started.
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 60 * UNIT);
    let status = s.breaker.status(&s.protocol, &s.token.address);
    assert_eq!(status.allowance, 100 * UNIT);
    assert_eq!(s.outflow(&alice, 40 * UNIT), None);
}

#[test]
fn inflows_raise_the_allowance() {
    let s = Setup::new(1_000 * UNIT);
    s.fund_protocol(1_000 * UNIT);
    assert_eq!(
        s.breaker.status(&s.protocol, &s.token.address).allowance,
        200 * UNIT
    );
}

#[test]
fn settle_without_sending_tokens_fails() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    let result = s
        .breaker
        .try_settle(&s.protocol, &s.token.address, &alice, &(10 * UNIT));
    assert_eq!(result, Err(Ok(Error::NotReceived.into())));
}

#[test]
fn escrowed_tokens_cannot_be_settled_twice() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 500 * UNIT); // held: the breaker now holds 500
    s.breaker.reset(&s.protocol, &s.token.address);

    let result = s
        .breaker
        .try_settle(&s.protocol, &s.token.address, &alice, &(10 * UNIT));
    assert_eq!(result, Err(Ok(Error::NotReceived.into())));
}

#[test]
fn unprotected_caller_is_rejected() {
    let s = Setup::new(1_000 * UNIT);
    let stranger = s.user();
    let alice = s.user();
    s.sac.mint(&stranger, &(10 * UNIT));
    s.token
        .transfer(&stranger, &s.breaker.address, &(10 * UNIT));

    let result = s
        .breaker
        .try_settle(&stranger, &s.token.address, &alice, &(10 * UNIT));
    assert_eq!(result, Err(Ok(Error::NotProtected.into())));
}

#[test]
fn unprotecting_a_contract_blocks_it() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.breaker.set_protected(&s.protocol, &false);
    s.token.transfer(&s.protocol, &s.breaker.address, &UNIT);
    let result = s
        .breaker
        .try_settle(&s.protocol, &s.token.address, &alice, &UNIT);
    assert_eq!(result, Err(Ok(Error::NotProtected.into())));
}

#[test]
fn token_without_limit_fails_closed() {
    let s = Setup::new(1_000 * UNIT);
    let other = s
        .env
        .register_stellar_asset_contract_v2(Address::generate(&s.env))
        .address();
    let alice = s.user();
    let result = s.breaker.try_settle(&s.protocol, &other, &alice, &UNIT);
    assert_eq!(result, Err(Ok(Error::NotConfigured.into())));
}

#[test]
fn amount_must_be_positive() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    for amount in [0, -1, i128::MIN] {
        let result = s
            .breaker
            .try_settle(&s.protocol, &s.token.address, &alice, &amount);
        assert_eq!(result, Err(Ok(Error::InvalidAmount.into())));
    }
}

#[test]
fn breaker_cannot_pay_itself() {
    let s = Setup::new(1_000 * UNIT);
    s.token.transfer(&s.protocol, &s.breaker.address, &UNIT);
    let result = s
        .breaker
        .try_settle(&s.protocol, &s.token.address, &s.breaker.address, &UNIT);
    assert_eq!(result, Err(Ok(Error::InvalidRecipient.into())));
}

#[test]
fn settle_requires_the_protocols_authorization() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, UNIT);
    let auths = s.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, s.protocol);
}

#[test]
fn settle_without_authorization_fails() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.token.transfer(&s.protocol, &s.breaker.address, &UNIT);
    s.env.set_auths(&[]);
    assert!(s
        .breaker
        .try_settle(&s.protocol, &s.token.address, &alice, &UNIT)
        .is_err());
}

#[test]
fn limits_are_per_protocol() {
    let s = Setup::new(1_000 * UNIT);
    let second = s.user();
    s.breaker.set_protected(&second, &true);
    s.breaker
        .set_limit(&second, &s.token.address, &limit_10pct());
    s.sac.mint(&second, &(1_000 * UNIT));
    let alice = s.user();

    s.outflow(&alice, 200 * UNIT); // trips the first protocol only

    s.token.transfer(&second, &s.breaker.address, &(100 * UNIT));
    let result = s
        .breaker
        .settle(&second, &s.token.address, &alice, &(100 * UNIT));
    assert_eq!(result, None);
}
