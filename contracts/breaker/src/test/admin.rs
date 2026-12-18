use soroban_sdk::IntoVal;

use super::setup::{limit_10pct, Setup, START, UNIT};
use crate::{contract::MAX_DURATION, Error, Limit};

#[test]
fn constructor_sets_roles() {
    let s = Setup::new(0);
    assert_eq!(s.breaker.admin(), s.admin);
    assert_eq!(s.breaker.guardian(), s.guardian);
    assert_eq!(s.breaker.pending_admin(), None);
    assert!(s.breaker.is_protected(&s.protocol));
    assert_eq!(
        s.breaker.limit(&s.protocol, &s.token.address),
        Some(limit_10pct())
    );
}

#[test]
fn set_limit_requires_admin() {
    let s = Setup::new(0);
    s.set_limit(&limit_10pct());
    assert_eq!(s.env.auths()[0].0, s.admin);

    s.only_auth(
        &s.guardian,
        "set_limit",
        (s.protocol.clone(), s.token.address.clone(), limit_10pct()).into_val(&s.env),
    );
    assert!(s
        .breaker
        .try_set_limit(&s.protocol, &s.token.address, &limit_10pct())
        .is_err());
}

#[test]
fn invalid_limits_are_rejected() {
    let s = Setup::new(0);
    let base = limit_10pct();
    let bad = [
        Limit {
            max_bps: 10_001,
            ..base.clone()
        },
        Limit {
            min_allowance: -1,
            ..base.clone()
        },
        Limit {
            window: 11,
            ..base.clone()
        },
        Limit {
            window: MAX_DURATION + 1,
            ..base.clone()
        },
        Limit {
            hold_period: 0,
            ..base.clone()
        },
        Limit {
            hold_period: MAX_DURATION + 1,
            ..base.clone()
        },
        Limit {
            cooldown: MAX_DURATION + 1,
            ..base.clone()
        },
    ];
    for limit in bad.iter() {
        assert_eq!(
            s.breaker
                .try_set_limit(&s.protocol, &s.token.address, limit),
            Err(Ok(Error::InvalidLimit.into())),
            "{limit:?}"
        );
    }
    // Edge values are fine.
    s.set_limit(&Limit {
        max_bps: 10_000,
        min_allowance: 0,
        window: 12,
        hold_period: 1,
        cooldown: 0,
    });
    s.set_limit(&Limit {
        max_bps: 0,
        min_allowance: 0,
        window: MAX_DURATION,
        hold_period: MAX_DURATION,
        cooldown: MAX_DURATION,
    });
}

#[test]
fn zero_limit_holds_every_outflow() {
    let s = Setup::new(1_000 * UNIT);
    s.set_limit(&Limit {
        max_bps: 0,
        min_allowance: 0,
        ..limit_10pct()
    });
    let alice = s.user();
    assert!(s.outflow(&alice, 1).is_some());
}

#[test]
fn changing_the_limit_keeps_usage_unless_the_window_changes() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 80 * UNIT);

    s.set_limit(&Limit {
        max_bps: 2_000,
        ..limit_10pct()
    });
    assert_eq!(
        s.breaker.status(&s.protocol, &s.token.address).used,
        80 * UNIT
    );

    s.set_limit(&Limit {
        window: 7_200,
        ..limit_10pct()
    });
    assert_eq!(s.breaker.status(&s.protocol, &s.token.address).used, 0);
}

#[test]
fn removed_limit_fails_closed() {
    let s = Setup::new(1_000 * UNIT);
    s.breaker.remove_limit(&s.protocol, &s.token.address);
    assert_eq!(s.breaker.limit(&s.protocol, &s.token.address), None);
    let alice = s.user();
    s.token.transfer(&s.protocol, &s.breaker.address, &UNIT);
    assert_eq!(
        s.breaker
            .try_settle(&s.protocol, &s.token.address, &alice, &UNIT),
        Err(Ok(Error::NotConfigured.into()))
    );
    assert_eq!(
        s.breaker.try_status(&s.protocol, &s.token.address),
        Err(Ok(Error::NotConfigured.into()))
    );
}

#[test]
fn guardian_can_trip_by_hand() {
    let s = Setup::new(1_000 * UNIT);
    s.breaker
        .trip(&s.guardian, &s.protocol, &s.token.address, &600);
    assert_eq!(s.env.auths()[0].0, s.guardian);
    assert_eq!(
        s.breaker
            .status(&s.protocol, &s.token.address)
            .tripped_until,
        START + 600
    );
    let alice = s.user();
    assert!(s.outflow(&alice, UNIT).is_some());
}

#[test]
fn manual_trip_never_shortens_a_trip() {
    let s = Setup::new(1_000 * UNIT);
    s.breaker
        .trip(&s.guardian, &s.protocol, &s.token.address, &6_000);
    s.breaker
        .trip(&s.guardian, &s.protocol, &s.token.address, &60);
    assert_eq!(
        s.breaker
            .status(&s.protocol, &s.token.address)
            .tripped_until,
        START + 6_000
    );
}

#[test]
fn manual_trip_checks_caller_and_duration() {
    let s = Setup::new(1_000 * UNIT);
    let stranger = s.user();
    assert_eq!(
        s.breaker
            .try_trip(&stranger, &s.protocol, &s.token.address, &60),
        Err(Ok(Error::Unauthorized.into()))
    );
    assert_eq!(
        s.breaker
            .try_trip(&s.guardian, &s.protocol, &s.token.address, &0),
        Err(Ok(Error::InvalidDuration.into()))
    );
    assert_eq!(
        s.breaker.try_trip(
            &s.guardian,
            &s.protocol,
            &s.token.address,
            &(MAX_DURATION + 1)
        ),
        Err(Ok(Error::InvalidDuration.into()))
    );
    // Admin can trip too.
    s.breaker.trip(&s.admin, &s.protocol, &s.token.address, &60);
}

#[test]
fn admin_reset_clears_a_trip_but_keeps_usage() {
    let s = Setup::new(1_000 * UNIT);
    let alice = s.user();
    s.outflow(&alice, 90 * UNIT);
    s.outflow(&alice, 50 * UNIT); // held, trips
    s.breaker.reset(&s.protocol, &s.token.address);

    let status = s.breaker.status(&s.protocol, &s.token.address);
    assert_eq!(status.tripped_until, 0);
    assert_eq!(status.used, 90 * UNIT);
    assert_eq!(s.outflow(&alice, 5 * UNIT), None);
}

#[test]
fn admin_handover_takes_two_steps() {
    let s = Setup::new(0);
    let next = s.user();
    s.breaker.propose_admin(&next);
    assert_eq!(s.breaker.admin(), s.admin);
    assert_eq!(s.breaker.pending_admin(), Some(next.clone()));

    s.breaker.accept_admin();
    assert_eq!(s.env.auths()[0].0, next);
    assert_eq!(s.breaker.admin(), next);
    assert_eq!(s.breaker.pending_admin(), None);
    assert_eq!(
        s.breaker.try_accept_admin(),
        Err(Ok(Error::NoPendingAdmin.into()))
    );
}

#[test]
fn accept_admin_needs_the_new_admins_authorization() {
    let s = Setup::new(0);
    let next = s.user();
    s.breaker.propose_admin(&next);
    s.only_auth(&s.admin, "accept_admin", ().into_val(&s.env));
    assert!(s.breaker.try_accept_admin().is_err());
}

#[test]
fn admin_can_replace_the_guardian() {
    let s = Setup::new(1_000 * UNIT);
    let new_guardian = s.user();
    s.breaker.set_guardian(&new_guardian);
    assert_eq!(s.breaker.guardian(), new_guardian);
    assert_eq!(
        s.breaker
            .try_trip(&s.guardian, &s.protocol, &s.token.address, &60),
        Err(Ok(Error::Unauthorized.into()))
    );
}
