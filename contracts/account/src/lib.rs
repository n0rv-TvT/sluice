#![no_std]
//! # Sluice Account: a spending budget for AI agents and hot keys
//!
//! A Soroban smart account (a contract account with `__check_auth`) with two
//! kinds of signer:
//!
//! - **Owner**: a person's key. Anything the owner signs is allowed.
//! - **Agents**: keys an AI agent or a bot holds. On their own, they may
//!   spend each token only within a rolling budget the owner sets (for
//!   example 20 XLM per hour), and may call only contracts the owner has
//!   allowed.
//!
//! The account checks every call it authorizes, including the token
//! transfers made deep inside another app (a swap, a payment protocol). The
//! budget therefore holds in any app the agent uses, without that app
//! changing anything.
//!
//! A payment above the budget is refused, and the agent has two ways on:
//!
//! - the owner co-signs it, and it goes through at once; or
//! - the agent asks for it with [`SluiceAccount::queue`]. The payment then
//!   waits for the hold period. The owner can cancel it in that time;
//!   after it, anyone can execute it.
//!
//! This is the Sluice breaker's rule applied to a wallet: a stolen or
//! tricked agent key gets at most what is left of its budget, and anything
//! bigger waits where the owner can stop it.
//!
//! ## What an agent cannot do alone
//!
//! - spend a token that has no budget, or more than its budget;
//! - call `approve`, `transfer_from`, `burn` or `burn_from` on any contract
//!   (an allowance would let spending bypass the budget later);
//! - call a contract the owner has not allowed;
//! - change the account (signers, budgets, allowed contracts, hold period),
//!   cancel a queued payment, or deploy contracts.
//!
//! ## Signatures
//!
//! The signature is a list of `{ public_key, signature }` (ed25519 over the
//! authorization payload), the same shape the Stellar SDKs produce for
//! ed25519 signers. One or two signers per authorization.

mod contract;
mod errors;
mod events;
mod policy;
mod storage;
mod types;

pub use contract::{SluiceAccount, SluiceAccountClient, MAX_DURATION};
pub use errors::AccountError;
pub use types::{Budget, Payment, Signature, Spending};

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod test;
