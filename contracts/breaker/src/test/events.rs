use soroban_sdk::{testutils::Events as _, Event};

use super::setup::{Setup, START, UNIT};
use crate::events::{ClaimFrozen, ClaimPaid, ClaimRefunded, OutflowHeld, OutflowSent, Tripped};

fn assert_emitted<E: Event>(s: &Setup, event: E) {
    let expected = event.to_xdr(&s.env, &s.breaker.address);
    let all = s.env.events().all().filter_by_contract(&s.breaker.address);
    assert!(
        all.events().contains(&expected),
        "event not found: {expected:?}\nemitted: {all:?}"
    );
}

#[test]
fn paid_outflow_emits_outflow_sent() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 60 * UNIT);
    assert_emitted(
        &s,
        OutflowSent {
            protocol: s.protocol.clone(),
            token: s.token.address.clone(),
            to: alice,
            amount: 60 * UNIT,
            used: 60 * UNIT,
            allowance: 100 * UNIT,
        },
    );
}

#[test]
fn breach_emits_tripped_and_outflow_held() {
    let s = Setup::new(1_000 * UNIT);
    let attacker = s.user();
    s.outflow(&attacker, 700 * UNIT);
    assert_emitted(
        &s,
        Tripped {
            protocol: s.protocol.clone(),
            token: s.token.address.clone(),
            until: START + 3_600,
            attempted: 700 * UNIT,
            used: 0,
            allowance: 100 * UNIT,
        },
    );
    assert_emitted(
        &s,
        OutflowHeld {
            protocol: s.protocol.clone(),
            token: s.token.address.clone(),
            id: 1,
            to: attacker,
            amount: 700 * UNIT,
            release_at: START + 86_400,
        },
    );
}

#[test]
fn claim_lifecycle_emits_events() {
    let s = Setup::new(1_000 * UNIT);
    let attacker = s.user();
    let bob = s.user();
    s.outflow(&attacker, 700 * UNIT); // claim 1
    s.outflow(&bob, 10 * UNIT); // claim 2 (tripped)

    s.breaker.freeze(&s.guardian, &1);
    assert_emitted(
        &s,
        ClaimFrozen {
            id: 1,
            by: s.guardian.clone(),
        },
    );

    s.breaker.refund(&1);
    assert_emitted(
        &s,
        ClaimRefunded {
            id: 1,
            protocol: s.protocol.clone(),
            amount: 700 * UNIT,
        },
    );

    s.advance(86_400);
    s.breaker.claim(&2);
    assert_emitted(
        &s,
        ClaimPaid {
            id: 2,
            to: bob,
            amount: 10 * UNIT,
        },
    );
}
