use soroban_sdk::{contracttype, Address, BytesN};

/// One ed25519 signature over the authorization payload.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Signature {
    pub public_key: BytesN<32>,
    pub signature: BytesN<64>,
}

/// What the agents may spend of one token.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Budget {
    /// Most the agents may spend in any rolling window, in token units.
    pub amount: i128,
    /// Window length in seconds.
    pub window: u64,
}

/// A payment an agent asked for above its budget, waiting for the hold period.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Payment {
    pub token: Address,
    pub to: Address,
    pub amount: i128,
    /// From this time on, anyone can execute it.
    pub release_at: u64,
}

/// Where the agents stand against a token's budget right now.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Spending {
    pub budget: i128,
    /// Spent by agents in the current window.
    pub spent: i128,
    pub remaining: i128,
}
