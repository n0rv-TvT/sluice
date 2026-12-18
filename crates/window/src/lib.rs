#![no_std]
//! Rolling-window accounting of outflows, shared by the Sluice breaker and
//! Sluice Account.
//!
//! A window of `window` seconds is split into [`BUCKETS`] buckets of
//! `ceil(window / BUCKETS)` seconds. Outflows are added to the bucket of the
//! current time. The ring keeps one bucket more than the window needs, so an
//! outflow stays counted for at least `window` seconds (and at most
//! `window + 2 * bucket width`). Storage stays the same size whatever the
//! number of outflows.

use soroban_sdk::{contracttype, Env, Vec};

/// Basis points in 100 %.
pub const BPS: i128 = 10_000;

/// Buckets per window.
pub const BUCKETS: u64 = 12;
/// Slots in the ring: one more than [`BUCKETS`].
pub const RING: u32 = (BUCKETS + 1) as u32;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Slot {
    /// Bucket number: `timestamp / bucket width`.
    pub epoch: u64,
    pub amount: i128,
}

/// Width of one bucket, in seconds.
pub fn bucket_width(window: u64) -> u64 {
    window.div_ceil(BUCKETS).max(1)
}

/// An empty ring.
pub fn empty(env: &Env) -> Vec<Slot> {
    let mut slots = Vec::new(env);
    for _ in 0..RING {
        slots.push_back(Slot {
            epoch: 0,
            amount: 0,
        });
    }
    slots
}

/// Total recorded in the buckets that are still inside the window at `now`.
pub fn used(slots: &Vec<Slot>, now: u64, width: u64) -> i128 {
    let current = now / width;
    let mut total: i128 = 0;
    for slot in slots.iter() {
        if slot.epoch <= current && current - slot.epoch <= BUCKETS {
            // Every recorded amount passed the allowance check, so the sum is
            // bounded by allowances that fit in i128.
            total = total.saturating_add(slot.amount);
        }
    }
    total
}

/// Adds `amount` to the bucket of `now`. Returns `None` on overflow.
pub fn record(slots: &mut Vec<Slot>, now: u64, width: u64, amount: i128) -> Option<()> {
    let current = now / width;
    let index = (current % RING as u64) as u32;
    let slot = slots.get(index)?;
    let updated = if slot.epoch == current {
        Slot {
            epoch: current,
            amount: slot.amount.checked_add(amount)?,
        }
    } else {
        // The slot holds a bucket at least RING widths old, outside the window.
        Slot {
            epoch: current,
            amount,
        }
    };
    slots.set(index, updated);
    Some(())
}

/// What may leave in one window: `max_bps` of `reference`, but never less
/// than `floor`. `reference` is the liquidity the limit is measured against
/// (the balance plus what already left in the window).
pub fn allowance(reference: i128, max_bps: u32, floor: i128) -> i128 {
    let share = reference.max(0).saturating_mul(max_bps as i128) / BPS;
    share.max(floor)
}

#[cfg(test)]
mod test {
    extern crate std;

    use super::*;

    #[test]
    fn allowance_takes_the_larger_of_share_and_floor() {
        assert_eq!(allowance(10_000, 1_000, 50), 1_000);
        assert_eq!(allowance(100, 1_000, 50), 50);
        assert_eq!(allowance(-5, 1_000, 50), 50);
        // Saturates instead of overflowing.
        assert_eq!(allowance(i128::MAX, 10_000, 0), i128::MAX / BPS);
        assert_eq!(allowance(10_000, 0, 20), 20);
    }

    #[test]
    fn amounts_leave_the_window_after_it_passes() {
        let env = Env::default();
        let width = bucket_width(3_600);
        let mut slots = empty(&env);
        record(&mut slots, 1_000, width, 7).unwrap();
        record(&mut slots, 1_100, width, 5).unwrap();
        assert_eq!(used(&slots, 1_100, width), 12);
        // Still counted a full window later, gone two buckets after that.
        assert_eq!(used(&slots, 1_000 + 3_600, width), 12);
        assert_eq!(used(&slots, 1_100 + 3_600 + 2 * width, width), 0);
    }
}
