use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    /// The caller is not a protected contract.
    NotProtected = 1,
    /// No limit is set for this contract and token. Sluice fails closed.
    NotConfigured = 2,
    /// Amounts must be positive.
    InvalidAmount = 3,
    /// A limit field is out of range.
    InvalidLimit = 4,
    /// `settle` was called without first sending the tokens to the breaker.
    NotReceived = 5,
    /// `check`: the outflow would exceed the window allowance.
    RateLimited = 6,
    /// `check`: the breaker is tripped.
    Tripped = 7,
    ClaimNotFound = 8,
    /// The claim's hold period has not ended yet.
    ClaimNotReady = 9,
    /// The claim is frozen; only the admin can release or refund it.
    ClaimFrozen = 10,
    /// The claim is already frozen.
    AlreadyFrozen = 11,
    /// The caller is neither the guardian nor the admin.
    Unauthorized = 12,
    NoPendingAdmin = 13,
    /// The breaker itself cannot be a recipient.
    InvalidRecipient = 14,
    /// A trip duration is zero or longer than the maximum.
    InvalidDuration = 15,
    Overflow = 16,
}
