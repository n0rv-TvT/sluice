#![no_std]
//! # Sluice: an outflow circuit breaker for Soroban protocols
//!
//! Most DeFi exploits end the same way: the pool is emptied in one or a few
//! transactions, long before anyone can react. Sluice caps how fast a token
//! can leave a protocol. Outflows within the cap go straight through; the
//! first outflow that would exceed it trips the breaker, and that outflow and
//! every outflow after it are held in escrow until the hold period ends or the
//! team reviews them. An exploit then drains a slice, not the vault.
//!
//! ## How a protocol uses it
//!
//! Hold mode (recommended): instead of paying a user directly, the protected
//! contract sends the tokens to the breaker and calls [`Breaker::settle`] in
//! the same transaction:
//!
//! ```rust,ignore
//! token.transfer(&me, &breaker, &amount);
//! let held: Option<u64> = BreakerClient::new(&env, &breaker).settle(&me, &token_id, &to, &amount);
//! ```
//!
//! `settle` pays `to` at once when the outflow fits the rolling-window
//! allowance and returns `None`; otherwise it keeps the tokens, opens a claim
//! and returns `Some(claim_id)`.
//!
//! Check mode: a protocol that cannot route funds through the breaker calls
//! [`Breaker::check`] before each outflow. Over the limit, `check` fails and
//! the whole transaction reverts.
//!
//! ## Roles
//!
//! - **Admin** (protocol governance, ideally a multisig): sets limits,
//!   registers protected contracts, releases, refunds and resets.
//! - **Guardian** (a fast hot key or monitoring bot): can only *stop* money.
//!   It can trip the breaker and freeze held claims, never move funds.
//! - **Anyone** can pay out a held claim to its recipient once its hold
//!   period has passed and it is not frozen.
//!
//! ## Limit
//!
//! Per protected contract and token, the allowance for any rolling window is
//! `max(min_allowance, reference * max_bps / 10_000)`, where `reference` is
//! the protected contract's token balance before the outflow plus what already
//! left during the window (roughly the liquidity at the start of the window).

mod contract;
mod errors;
mod events;
use sluice_window as flow;
mod storage;
mod types;

pub use contract::{Breaker, BreakerClient};
pub use errors::Error;
pub use flow::{bucket_width, BUCKETS, RING};
pub use types::{Claim, ClaimStatus, Limit, Status};

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod test;
