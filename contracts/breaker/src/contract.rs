use soroban_sdk::{contract, contractimpl, panic_with_error, token, Address, Env};

use crate::errors::Error;
use crate::events::{
    AdminAccepted, AdminProposed, ClaimFrozen, ClaimPaid, ClaimRefunded, ClaimReleased,
    GuardianSet, LimitRemoved, LimitSet, ManualTrip, OutflowChecked, OutflowHeld, OutflowSent,
    ProtectedSet, TripReset, Tripped,
};
use crate::flow;
use crate::storage;
use crate::types::{Claim, ClaimStatus, Limit, Status};

/// Longest window, hold period, cooldown or manual trip: 30 days.
pub const MAX_DURATION: u64 = 30 * 24 * 60 * 60;
const BPS: i128 = 10_000;

#[contract]
pub struct Breaker;

// ---------------------------------------------------------------- helpers

/// `max(min_allowance, reference * max_bps / 10_000)`.
fn allowance(limit: &Limit, reference: i128) -> i128 {
    let share = reference.max(0).saturating_mul(limit.max_bps as i128) / BPS;
    share.max(limit.min_allowance)
}

fn require_admin(env: &Env) -> Address {
    let admin = storage::admin(env);
    admin.require_auth();
    admin
}

fn require_guardian_or_admin(env: &Env, caller: &Address) {
    if *caller != storage::guardian(env) && *caller != storage::admin(env) {
        panic_with_error!(env, Error::Unauthorized);
    }
    caller.require_auth();
}

/// The caller must be a protected contract and must authorize the call. A
/// contract that calls the breaker directly authorizes it automatically.
fn require_protected(env: &Env, protocol: &Address) {
    protocol.require_auth();
    if !storage::is_protected(env, protocol) {
        panic_with_error!(env, Error::NotProtected);
    }
}

fn require_positive(env: &Env, amount: i128) {
    if amount <= 0 {
        panic_with_error!(env, Error::InvalidAmount);
    }
}

fn load_limit(env: &Env, protocol: &Address, token: &Address) -> Limit {
    storage::limit(env, protocol, token)
        .unwrap_or_else(|| panic_with_error!(env, Error::NotConfigured))
}

fn load_claim(env: &Env, id: u64) -> Claim {
    storage::claim(env, id).unwrap_or_else(|| panic_with_error!(env, Error::ClaimNotFound))
}

fn validate(env: &Env, limit: &Limit) {
    let valid = limit.max_bps as i128 <= BPS
        && limit.min_allowance >= 0
        && limit.window >= flow::BUCKETS
        && limit.window <= MAX_DURATION
        && limit.hold_period > 0
        && limit.hold_period <= MAX_DURATION
        && limit.cooldown <= MAX_DURATION;
    if !valid {
        panic_with_error!(env, Error::InvalidLimit);
    }
}

fn add(env: &Env, a: i128, b: i128) -> i128 {
    a.checked_add(b)
        .unwrap_or_else(|| panic_with_error!(env, Error::Overflow))
}

/// Window usage, reference liquidity and allowance for an outflow.
/// `liquidity` is the protected contract's balance before the outflow.
struct Window {
    width: u64,
    used: i128,
    allowance: i128,
}

fn window(
    env: &Env,
    limit: &Limit,
    slots: &soroban_sdk::Vec<flow::Slot>,
    liquidity: i128,
) -> Window {
    let now = env.ledger().timestamp();
    let width = flow::bucket_width(limit.window);
    let used = flow::used(slots, now, width);
    let reference = liquidity.saturating_add(used);
    Window {
        width,
        used,
        allowance: allowance(limit, reference),
    }
}

/// Removes a claim from escrow and pays `recipient`. Storage is updated
/// before the token call.
fn pay_out(env: &Env, id: u64, claim: &Claim, recipient: &Address) {
    storage::remove_claim(env, id);
    let escrowed = storage::escrowed(env, &claim.token);
    storage::set_escrowed(env, &claim.token, escrowed - claim.amount);
    token::TokenClient::new(env, &claim.token).transfer(
        &env.current_contract_address(),
        recipient,
        &claim.amount,
    );
}

#[contractimpl]
impl Breaker {
    pub fn __constructor(env: Env, admin: Address, guardian: Address) {
        storage::set_admin(&env, &admin);
        storage::set_guardian(&env, &guardian);
        storage::bump_instance(&env);
    }

    // ============================================================ protected contracts

    /// Hold mode. The protected contract has already sent `amount` of `token`
    /// to the breaker in this transaction. If the outflow fits the window
    /// allowance and the breaker is not tripped, `to` is paid now and the
    /// result is `None`. Otherwise the tokens stay in escrow as a claim, the
    /// breaker trips, and the result is `Some(claim_id)`.
    pub fn settle(
        env: Env,
        protocol: Address,
        token: Address,
        to: Address,
        amount: i128,
    ) -> Option<u64> {
        require_protected(&env, &protocol);
        require_positive(&env, amount);
        let me = env.current_contract_address();
        if to == me {
            panic_with_error!(&env, Error::InvalidRecipient);
        }
        let limit = load_limit(&env, &protocol, &token);
        storage::bump_instance(&env);

        // The tokens must already be here, on top of what the breaker escrows.
        let client = token::TokenClient::new(&env, &token);
        let escrowed = storage::escrowed(&env, &token);
        if client.balance(&me).saturating_sub(escrowed) < amount {
            panic_with_error!(&env, Error::NotReceived);
        }

        let now = env.ledger().timestamp();
        let mut slots = storage::flow(&env, &protocol, &token);
        // The protected contract's balance before this outflow.
        let liquidity = add(&env, client.balance(&protocol), amount);
        let w = window(&env, &limit, &slots, liquidity);
        let tripped_until = storage::tripped_until(&env, &protocol, &token);
        let tripped = tripped_until > now;
        let fits = w
            .used
            .checked_add(amount)
            .is_some_and(|total| total <= w.allowance);

        if !tripped && fits {
            flow::record(&mut slots, now, w.width, amount)
                .unwrap_or_else(|| panic_with_error!(&env, Error::Overflow));
            storage::set_flow(&env, &protocol, &token, &slots);
            client.transfer(&me, &to, &amount);
            OutflowSent {
                protocol,
                token,
                to,
                amount,
                used: w.used + amount,
                allowance: w.allowance,
            }
            .publish(&env);
            return None;
        }

        if !tripped {
            let until = now.saturating_add(limit.cooldown);
            storage::set_tripped_until(
                &env,
                &protocol,
                &token,
                if limit.cooldown > 0 { until } else { 0 },
            );
            Tripped {
                protocol: protocol.clone(),
                token: token.clone(),
                until,
                attempted: amount,
                used: w.used,
                allowance: w.allowance,
            }
            .publish(&env);
        }

        let id = storage::next_claim_id(&env);
        let release_at = now.saturating_add(limit.hold_period);
        storage::set_claim(
            &env,
            id,
            &Claim {
                protocol: protocol.clone(),
                token: token.clone(),
                to: to.clone(),
                amount,
                created_at: now,
                release_at,
                status: ClaimStatus::Held,
            },
        );
        storage::set_escrowed(&env, &token, add(&env, escrowed, amount));
        OutflowHeld {
            protocol,
            token,
            id,
            to,
            amount,
            release_at,
        }
        .publish(&env);
        Some(id)
    }

    /// Check mode. Records an outflow the protected contract is about to make
    /// itself. Fails with `RateLimited` over the allowance and with `Tripped`
    /// while the breaker is tripped, which reverts the whole transaction.
    ///
    /// A failed check leaves no trace on chain (the transaction reverts), so
    /// check mode cannot trip the breaker by itself; hold mode can.
    pub fn check(env: Env, protocol: Address, token: Address, amount: i128) {
        require_protected(&env, &protocol);
        require_positive(&env, amount);
        let limit = load_limit(&env, &protocol, &token);
        storage::bump_instance(&env);

        let now = env.ledger().timestamp();
        if storage::tripped_until(&env, &protocol, &token) > now {
            panic_with_error!(&env, Error::Tripped);
        }
        let client = token::TokenClient::new(&env, &token);
        let mut slots = storage::flow(&env, &protocol, &token);
        let w = window(&env, &limit, &slots, client.balance(&protocol));
        let fits = w
            .used
            .checked_add(amount)
            .is_some_and(|total| total <= w.allowance);
        if !fits {
            panic_with_error!(&env, Error::RateLimited);
        }
        flow::record(&mut slots, now, w.width, amount)
            .unwrap_or_else(|| panic_with_error!(&env, Error::Overflow));
        storage::set_flow(&env, &protocol, &token, &slots);
        OutflowChecked {
            protocol,
            token,
            amount,
            used: w.used + amount,
            allowance: w.allowance,
        }
        .publish(&env);
    }

    // ============================================================ anyone

    /// Pays a held claim to its recipient once its hold period has ended.
    /// Anyone can call this; the tokens always go to the claim's recipient.
    pub fn claim(env: Env, id: u64) {
        let claim = load_claim(&env, id);
        if claim.status == ClaimStatus::Frozen {
            panic_with_error!(&env, Error::ClaimFrozen);
        }
        if env.ledger().timestamp() < claim.release_at {
            panic_with_error!(&env, Error::ClaimNotReady);
        }
        storage::bump_instance(&env);
        pay_out(&env, id, &claim, &claim.to);
        ClaimPaid {
            id,
            to: claim.to,
            amount: claim.amount,
        }
        .publish(&env);
    }

    // ============================================================ guardian or admin

    /// Trips the breaker by hand for `duration` seconds: every outflow of
    /// `token` from `protocol` is held until then. Never shortens a trip.
    pub fn trip(env: Env, caller: Address, protocol: Address, token: Address, duration: u64) {
        require_guardian_or_admin(&env, &caller);
        load_limit(&env, &protocol, &token);
        if duration == 0 || duration > MAX_DURATION {
            panic_with_error!(&env, Error::InvalidDuration);
        }
        storage::bump_instance(&env);
        let until = env
            .ledger()
            .timestamp()
            .saturating_add(duration)
            .max(storage::tripped_until(&env, &protocol, &token));
        storage::set_tripped_until(&env, &protocol, &token, until);
        ManualTrip {
            protocol,
            token,
            until,
            by: caller,
        }
        .publish(&env);
    }

    /// Freezes a held claim so it cannot be paid out after its hold period.
    /// Only the admin can then release or refund it.
    pub fn freeze(env: Env, caller: Address, id: u64) {
        require_guardian_or_admin(&env, &caller);
        let mut claim = load_claim(&env, id);
        if claim.status == ClaimStatus::Frozen {
            panic_with_error!(&env, Error::AlreadyFrozen);
        }
        storage::bump_instance(&env);
        claim.status = ClaimStatus::Frozen;
        storage::set_claim(&env, id, &claim);
        ClaimFrozen { id, by: caller }.publish(&env);
    }

    // ============================================================ admin

    /// Clears a trip. Window usage is kept, so the allowance still applies.
    pub fn reset(env: Env, protocol: Address, token: Address) {
        require_admin(&env);
        storage::bump_instance(&env);
        storage::set_tripped_until(&env, &protocol, &token, 0);
        TripReset { protocol, token }.publish(&env);
    }

    /// Pays a claim (held or frozen) to its recipient now.
    pub fn release(env: Env, id: u64) {
        require_admin(&env);
        let claim = load_claim(&env, id);
        storage::bump_instance(&env);
        pay_out(&env, id, &claim, &claim.to);
        ClaimReleased {
            id,
            to: claim.to,
            amount: claim.amount,
        }
        .publish(&env);
    }

    /// Sends a claim (held or frozen) back to the protected contract it came
    /// from. Funds can only go back where they came from, never elsewhere.
    pub fn refund(env: Env, id: u64) {
        require_admin(&env);
        let claim = load_claim(&env, id);
        storage::bump_instance(&env);
        pay_out(&env, id, &claim, &claim.protocol);
        ClaimRefunded {
            id,
            protocol: claim.protocol,
            amount: claim.amount,
        }
        .publish(&env);
    }

    /// Lets (or stops letting) `protocol` call `settle` and `check`.
    pub fn set_protected(env: Env, protocol: Address, enabled: bool) {
        require_admin(&env);
        storage::bump_instance(&env);
        storage::set_protected(&env, &protocol, enabled);
        ProtectedSet { protocol, enabled }.publish(&env);
    }

    /// Sets the limit for `protocol` and `token`. Window usage is kept unless
    /// the window length changes.
    pub fn set_limit(env: Env, protocol: Address, token: Address, limit: Limit) {
        require_admin(&env);
        validate(&env, &limit);
        storage::bump_instance(&env);
        let same_window =
            storage::limit(&env, &protocol, &token).is_some_and(|old| old.window == limit.window);
        if !same_window {
            storage::clear_flow(&env, &protocol, &token);
        }
        storage::set_limit(&env, &protocol, &token, &limit);
        LimitSet {
            protocol,
            token,
            limit,
        }
        .publish(&env);
    }

    /// Removes the limit. Outflows of `token` from `protocol` then fail
    /// (`NotConfigured`) until a new limit is set.
    pub fn remove_limit(env: Env, protocol: Address, token: Address) {
        require_admin(&env);
        storage::bump_instance(&env);
        storage::remove_limit(&env, &protocol, &token);
        storage::clear_flow(&env, &protocol, &token);
        storage::set_tripped_until(&env, &protocol, &token, 0);
        LimitRemoved { protocol, token }.publish(&env);
    }

    pub fn set_guardian(env: Env, guardian: Address) {
        require_admin(&env);
        storage::bump_instance(&env);
        storage::set_guardian(&env, &guardian);
        GuardianSet { guardian }.publish(&env);
    }

    /// First step of an admin handover. The new admin must call
    /// `accept_admin`.
    pub fn propose_admin(env: Env, new_admin: Address) {
        require_admin(&env);
        storage::bump_instance(&env);
        storage::set_pending_admin(&env, &new_admin);
        AdminProposed { admin: new_admin }.publish(&env);
    }

    pub fn accept_admin(env: Env) {
        let pending = storage::pending_admin(&env)
            .unwrap_or_else(|| panic_with_error!(&env, Error::NoPendingAdmin));
        pending.require_auth();
        storage::bump_instance(&env);
        storage::set_admin(&env, &pending);
        storage::clear_pending_admin(&env);
        AdminAccepted { admin: pending }.publish(&env);
    }

    // ============================================================ views

    pub fn admin(env: Env) -> Address {
        storage::admin(&env)
    }

    pub fn guardian(env: Env) -> Address {
        storage::guardian(&env)
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        storage::pending_admin(&env)
    }

    pub fn is_protected(env: Env, protocol: Address) -> bool {
        storage::is_protected(&env, &protocol)
    }

    pub fn limit(env: Env, protocol: Address, token: Address) -> Option<Limit> {
        storage::limit(&env, &protocol, &token)
    }

    /// Current window usage, allowance and trip state.
    pub fn status(env: Env, protocol: Address, token: Address) -> Status {
        let limit = load_limit(&env, &protocol, &token);
        let slots = storage::flow(&env, &protocol, &token);
        let liquidity = token::TokenClient::new(&env, &token).balance(&protocol);
        let w = window(&env, &limit, &slots, liquidity);
        let tripped_until = storage::tripped_until(&env, &protocol, &token);
        let tripped = tripped_until > env.ledger().timestamp();
        Status {
            allowance: w.allowance,
            used: w.used,
            remaining: if tripped {
                0
            } else {
                (w.allowance - w.used).max(0)
            },
            tripped_until: if tripped { tripped_until } else { 0 },
            escrowed: storage::escrowed(&env, &token),
        }
    }

    pub fn get_claim(env: Env, id: u64) -> Option<Claim> {
        storage::claim(&env, id)
    }

    /// Total of `token` held in claims.
    pub fn escrowed(env: Env, token: Address) -> i128 {
        storage::escrowed(&env, &token)
    }
}
