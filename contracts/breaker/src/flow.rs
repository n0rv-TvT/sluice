//! Rolling-window accounting of outflows.
//!
//! A window of `window` seconds is split into [`BUCKETS`] buckets of
//! `ceil(window / BUCKETS)` seconds. Outflows are added to the bucket of the
//! current time. The ring keeps one bucket more than the window needs, so an
//! outflow stays counted for at least `window` seconds (and at most
//! `window + 2 * bucket width`). Storage stays the same size whatever the
//! number of outflows.

use soroban_sdk::{contracttype, Env, Vec};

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
