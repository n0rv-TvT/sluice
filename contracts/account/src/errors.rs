use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum AccountError {
    /// The authorization carries no signature, or more than two.
    BadSignatureCount = 1,
    /// A signature is from a key that is neither the owner nor an agent.
    UnknownSigner = 2,
    /// Agents alone may not authorize this call.
    NotAllowed = 3,
    /// Agents have no budget for this token.
    NoBudget = 4,
    /// The payment does not fit what is left of the agents' budget.
    OverBudget = 5,
    InvalidAmount = 6,
    InvalidBudget = 7,
    PaymentNotFound = 8,
    /// The payment's hold period has not ended.
    PaymentNotReady = 9,
    InvalidDuration = 10,
    /// The key cannot take this role (an agent cannot be the owner).
    InvalidSigner = 11,
    Overflow = 12,
    /// A token transfer's arguments are not `(from, to, amount)`.
    BadArguments = 13,
}
