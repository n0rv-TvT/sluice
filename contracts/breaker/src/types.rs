use soroban_sdk::{contracttype, Address};

/// Rate limit for one protected contract and one token.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Limit {
    /// Share of the reference liquidity that may leave per window, in basis
    /// points (0 to 10 000). 1 000 = 10 %.
    pub max_bps: u32,
    /// Amount that may always leave per window, whatever the liquidity, so a
    /// small or new protocol is not blocked. In the token's smallest unit.
    pub min_allowance: i128,
    /// Length of the rolling window, in seconds.
    pub window: u64,
    /// Seconds a held outflow waits before anyone can pay it out.
    pub hold_period: u64,
    /// Seconds the breaker stays tripped after an outflow exceeds the limit.
    /// While tripped, every outflow is held.
    pub cooldown: u64,
}

/// State of a held outflow.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimStatus {
    /// Waiting for its hold period. Anyone can pay it out afterwards.
    Held,
    /// Frozen by the guardian or admin. Only the admin can release or refund it.
    Frozen,
}

/// An outflow the breaker is holding in escrow.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Claim {
    /// The protected contract the tokens came from. Refunds go back here.
    pub protocol: Address,
    pub token: Address,
    /// Who the protected contract meant to pay.
    pub to: Address,
    pub amount: i128,
    pub created_at: u64,
    /// From this time on, anyone can pay the claim out, unless it is frozen.
    pub release_at: u64,
    pub status: ClaimStatus,
}

/// Snapshot of one protected contract and token, for dashboards and scripts.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    /// Allowance for the current window, given the current liquidity.
    pub allowance: i128,
    /// Amount sent during the current window.
    pub used: i128,
    /// What can still leave before the breaker trips (0 while tripped).
    pub remaining: i128,
    /// The breaker holds every outflow until this time (0 = not tripped).
    pub tripped_until: u64,
    /// Total of this token the breaker holds in claims, across all contracts.
    pub escrowed: i128,
}
