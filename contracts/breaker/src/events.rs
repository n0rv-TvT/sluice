use soroban_sdk::{contractevent, Address};

use crate::types::Limit;

/// An outflow fit the allowance and was paid at once.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutflowSent {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
    pub to: Address,
    pub amount: i128,
    /// Window usage after this outflow.
    pub used: i128,
    pub allowance: i128,
}

/// An outflow was held in escrow as a claim.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutflowHeld {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
    pub id: u64,
    pub to: Address,
    pub amount: i128,
    pub release_at: u64,
}

/// `check` accepted an outflow (check mode).
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutflowChecked {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
    pub amount: i128,
    pub used: i128,
    pub allowance: i128,
}

/// An outflow exceeded the allowance and tripped the breaker.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tripped {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
    pub until: u64,
    /// The outflow that did not fit.
    pub attempted: i128,
    pub used: i128,
    pub allowance: i128,
}

/// The guardian or admin tripped the breaker by hand.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManualTrip {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
    pub until: u64,
    pub by: Address,
}

/// The admin cleared a trip.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TripReset {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimFrozen {
    #[topic]
    pub id: u64,
    pub by: Address,
}

/// A held claim was paid to its recipient after its hold period.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimPaid {
    #[topic]
    pub id: u64,
    pub to: Address,
    pub amount: i128,
}

/// The admin paid a claim to its recipient before its hold period ended, or
/// after it was frozen.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimReleased {
    #[topic]
    pub id: u64,
    pub to: Address,
    pub amount: i128,
}

/// The admin sent a claim back to the protected contract it came from.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimRefunded {
    #[topic]
    pub id: u64,
    pub protocol: Address,
    pub amount: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LimitSet {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
    pub limit: Limit,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LimitRemoved {
    #[topic]
    pub protocol: Address,
    #[topic]
    pub token: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProtectedSet {
    #[topic]
    pub protocol: Address,
    pub enabled: bool,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuardianSet {
    pub guardian: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminProposed {
    pub admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAccepted {
    pub admin: Address,
}
