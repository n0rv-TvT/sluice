use soroban_sdk::Address;

use super::setup::{Setup, UNIT};
use crate::Error;

/// What a protected contract does in check mode: check, then pay itself.
fn checked_outflow(s: &Setup, to: &Address, amount: i128) {
    s.breaker.check(&s.protocol, &s.token.address, &amount);
    s.token.transfer(&s.protocol, to, &amount);
}

#[test]
fn check_within_allowance_records_usage() {
    let s = Setup::new(1_000 * UNIT);
    s.breaker.check(&s.protocol, &s.token.address, &(60 * UNIT));

    let status = s.breaker.status(&s.protocol, &s.token.address);
    assert_eq!(status.used, 60 * UNIT);
    // The breaker itself moves no tokens in check mode.
    assert_eq!(s.token.balance(&s.protocol), 1_000 * UNIT);
    assert_eq!(s.token.balance(&s.breaker.address), 0);
}

#[test]
fn check_over_allowance_fails() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    checked_outflow(&s, &alice, 60 * UNIT);
    let result = s
        .breaker
        .try_check(&s.protocol, &s.token.address, &(41 * UNIT));
    assert_eq!(result, Err(Ok(Error::RateLimited.into())));
    // The failed check recorded nothing.
    assert_eq!(
        s.breaker.status(&s.protocol, &s.token.address).used,
        60 * UNIT
    );
}

#[test]
fn check_fails_while_tripped() {
    let s = Setup::new(1_000 * UNIT);
    s.breaker
        .trip(&s.guardian, &s.protocol, &s.token.address, &600);
    let result = s.breaker.try_check(&s.protocol, &s.token.address, &UNIT);
    assert_eq!(result, Err(Ok(Error::Tripped.into())));
}

#[test]
fn check_and_settle_share_one_window() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    checked_outflow(&s, &alice, 60 * UNIT);
    assert_eq!(s.outflow(&alice, 40 * UNIT), None);
    assert!(s.outflow(&alice, UNIT).is_some());
}

#[test]
fn check_requires_a_protected_caller() {
    let s = Setup::new(1_000 * UNIT);
    let stranger = s.user();
    let result = s.breaker.try_check(&stranger, &s.token.address, &UNIT);
    assert_eq!(result, Err(Ok(Error::NotProtected.into())));
}

#[test]
fn check_amount_must_be_positive() {
    let s = Setup::new(1_000 * UNIT);
    let result = s.breaker.try_check(&s.protocol, &s.token.address, &0);
    assert_eq!(result, Err(Ok(Error::InvalidAmount.into())));
}
