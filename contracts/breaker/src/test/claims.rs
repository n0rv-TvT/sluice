use soroban_sdk::IntoVal;

use super::setup::{Setup, START, UNIT};
use crate::{ClaimStatus, Error};

/// A breaker with one held claim (id 1) of 500 for `to`.
fn with_claim() -> (Setup<'static>, soroban_sdk::Address) {
    let s = Setup::new(1_000 * UNIT);
    let bob = s.user();
    assert_eq!(s.outflow(&bob, 500 * UNIT), Some(1));
    (s, bob)
}

#[test]
fn claim_before_hold_period_fails() {
    let (s, _) = with_claim();
    s.advance(86_399);
    assert_eq!(
        s.breaker.try_claim(&1),
        Err(Ok(Error::ClaimNotReady.into()))
    );
}

#[test]
fn anyone_can_pay_out_a_claim_after_its_hold_period() {
    let (s, bob) = with_claim();
    s.advance(86_400);
    // No authorization is needed: the tokens can only go to bob.
    s.env.set_auths(&[]);
    s.breaker.claim(&1);

    assert_eq!(s.token.balance(&bob), 500 * UNIT);
    assert_eq!(s.breaker.escrowed(&s.token.address), 0);
    assert_eq!(s.token.balance(&s.breaker.address), 0);
    assert_eq!(s.breaker.get_claim(&1), None);
}

#[test]
fn claim_cannot_be_paid_twice() {
    let (s, _) = with_claim();
    s.advance(86_400);
    s.breaker.claim(&1);
    assert_eq!(
        s.breaker.try_claim(&1),
        Err(Ok(Error::ClaimNotFound.into()))
    );
}

#[test]
fn unknown_claim_is_not_found() {
    let s = Setup::new(1_000 * UNIT);
    assert_eq!(
        s.breaker.try_claim(&7),
        Err(Ok(Error::ClaimNotFound.into()))
    );
}

#[test]
fn guardian_can_freeze_a_claim() {
    let (s, _) = with_claim();
    s.breaker.freeze(&s.guardian, &1);
    assert_eq!(s.env.auths()[0].0, s.guardian);
    assert_eq!(s.breaker.get_claim(&1).unwrap().status, ClaimStatus::Frozen);
}

#[test]
fn frozen_claim_cannot_be_paid_out_by_anyone() {
    let (s, _) = with_claim();
    s.breaker.freeze(&s.guardian, &1);
    s.advance(10 * 86_400);
    assert_eq!(s.breaker.try_claim(&1), Err(Ok(Error::ClaimFrozen.into())));
}

#[test]
fn freezing_twice_fails() {
    let (s, _) = with_claim();
    s.breaker.freeze(&s.guardian, &1);
    assert_eq!(
        s.breaker.try_freeze(&s.guardian, &1),
        Err(Ok(Error::AlreadyFrozen.into()))
    );
}

#[test]
fn stranger_cannot_freeze() {
    let (s, _) = with_claim();
    let stranger = s.user();
    assert_eq!(
        s.breaker.try_freeze(&stranger, &1),
        Err(Ok(Error::Unauthorized.into()))
    );
}

#[test]
fn admin_can_release_a_frozen_claim_to_its_recipient() {
    let (s, bob) = with_claim();
    s.breaker.freeze(&s.guardian, &1);
    s.breaker.release(&1);
    assert_eq!(s.env.auths()[0].0, s.admin);
    assert_eq!(s.token.balance(&bob), 500 * UNIT);
    assert_eq!(s.breaker.escrowed(&s.token.address), 0);
}

#[test]
fn admin_can_release_a_held_claim_early() {
    let (s, bob) = with_claim();
    s.breaker.release(&1);
    assert_eq!(s.token.balance(&bob), 500 * UNIT);
}

#[test]
fn admin_refund_sends_funds_back_to_the_protocol() {
    let (s, bob) = with_claim();
    s.breaker.freeze(&s.guardian, &1);
    s.breaker.refund(&1);
    assert_eq!(s.token.balance(&bob), 0);
    assert_eq!(s.token.balance(&s.protocol), 1_000 * UNIT);
    assert_eq!(s.breaker.escrowed(&s.token.address), 0);
    assert_eq!(s.breaker.get_claim(&1), None);
}

#[test]
fn guardian_cannot_release_or_refund() {
    // The guardian key can stop money but never move it.
    let (s, _) = with_claim();
    s.only_auth(&s.guardian, "release", (1u64,).into_val(&s.env));
    assert!(s.breaker.try_release(&1).is_err());
    s.only_auth(&s.guardian, "refund", (1u64,).into_val(&s.env));
    assert!(s.breaker.try_refund(&1).is_err());
    s.only_auth(
        &s.guardian,
        "reset",
        (s.protocol.clone(), s.token.address.clone()).into_val(&s.env),
    );
    assert!(s.breaker.try_reset(&s.protocol, &s.token.address).is_err());
}

#[test]
fn claims_keep_their_own_hold_period() {
    let s = Setup::new(1_000 * UNIT);
    let bob = s.user();
    s.outflow(&bob, 500 * UNIT); // claim 1 at START
    s.advance(1_000);
    s.outflow(&bob, UNIT); // claim 2 at START + 1000 (still tripped)
    assert_eq!(
        s.breaker.get_claim(&2).unwrap().release_at,
        START + 1_000 + 86_400
    );

    s.advance(86_400 - 1_000);
    s.breaker.claim(&1);
    assert_eq!(
        s.breaker.try_claim(&2),
        Err(Ok(Error::ClaimNotReady.into()))
    );
}
