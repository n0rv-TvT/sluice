//! Property tests: random sequences of outflows, inflows and time jumps.

use std::vec::Vec as StdVec;

use proptest::prelude::*;
use soroban_sdk::testutils::Address as _;
use soroban_sdk::Address;

use super::setup::{limit_10pct, Setup, UNIT};
use crate::Limit;

#[derive(Clone, Debug)]
enum Op {
    Outflow(i128),
    Inflow(i128),
    Wait(u64),
    ClaimAll,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        5 => (1i128..=200).prop_map(|units| Op::Outflow(units * UNIT)),
        1 => (1i128..=300).prop_map(|units| Op::Inflow(units * UNIT)),
        3 => (1u64..=2_000).prop_map(Op::Wait),
        1 => Just(Op::ClaimAll),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, .. ProptestConfig::default() })]

    /// With a fixed cap (no percentage), no window of `window` seconds ever
    /// sees more than the cap paid out, whatever the order and timing of
    /// outflows. Escrow accounting always matches the breaker's balance, and
    /// no tokens are created or lost.
    #[test]
    fn fixed_cap_is_never_exceeded(ops in proptest::collection::vec(op(), 1..40)) {
        let cap = 100 * UNIT;
        let window = 3_600u64;
        let s = Setup::new(1_000 * UNIT);
        s.set_limit(&Limit {
            max_bps: 0,
            min_allowance: cap,
            window,
            hold_period: 1_800,
            cooldown: 0,
        });
        let recipient = Address::generate(&s.env);
        let mut minted = 1_000 * UNIT;
        // (time, amount) of every outflow paid at once.
        let mut paid: StdVec<(u64, i128)> = StdVec::new();
        let mut claims: StdVec<u64> = StdVec::new();

        for op in ops {
            match op {
                Op::Outflow(amount) => {
                    if s.token.balance(&s.protocol) < amount {
                        continue;
                    }
                    match s.outflow(&recipient, amount) {
                        None => paid.push((s.now(), amount)),
                        Some(id) => claims.push(id),
                    }
                }
                Op::Inflow(amount) => {
                    s.fund_protocol(amount);
                    minted += amount;
                }
                Op::Wait(seconds) => s.advance(seconds),
                Op::ClaimAll => {
                    claims.retain(|id| s.breaker.try_claim(id).is_err());
                }
            }

            // Window property, checked at every paid outflow.
            for &(t, _) in paid.iter() {
                let in_window: i128 = paid
                    .iter()
                    .filter(|(u, _)| *u <= t && t - *u < window)
                    .map(|(_, a)| *a)
                    .sum();
                prop_assert!(in_window <= cap, "window ending {} paid {}", t, in_window);
            }
            // Escrow matches the breaker's balance.
            prop_assert_eq!(
                s.token.balance(&s.breaker.address),
                s.breaker.escrowed(&s.token.address)
            );
            // Conservation.
            let total = s.token.balance(&s.protocol)
                + s.token.balance(&s.breaker.address)
                + s.token.balance(&recipient);
            prop_assert_eq!(total, minted);
        }
    }

    /// With the default 10 % limit and no inflows, an attacker who drains in
    /// any pattern within one window gets at most 10 % of the starting
    /// liquidity paid out at once.
    #[test]
    fn drain_within_one_window_is_capped(amounts in proptest::collection::vec(1i128..=300, 1..30),
                                         gaps in proptest::collection::vec(0u64..=120, 30)) {
        let s = Setup::new(1_000 * UNIT);
        s.set_limit(&Limit { cooldown: 0, ..limit_10pct() });
        let attacker = Address::generate(&s.env);
        let start = s.now();
        for (i, units) in amounts.iter().enumerate() {
            let amount = units * UNIT;
            if s.now() - start >= 3_600 || s.token.balance(&s.protocol) < amount {
                break;
            }
            s.outflow(&attacker, amount);
            s.advance(gaps[i]);
        }
        prop_assert!(s.token.balance(&attacker) <= 100 * UNIT);
    }
}
