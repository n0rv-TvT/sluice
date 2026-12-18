use soroban_sdk::{contracttype, Address, Env, Vec};

use crate::flow::{self, Slot};
use crate::types::{Claim, Limit};

/// Ledgers per day at 5-second ledgers (an upper bound on real ledger time).
const DAY_IN_LEDGERS: u32 = 17_280;
/// Entries are extended to this TTL when they fall below the threshold.
const TTL_EXTEND_TO: u32 = 60 * DAY_IN_LEDGERS;
const TTL_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    // Instance storage
    Admin,
    PendingAdmin,
    Guardian,
    NextClaimId,
    // Persistent storage
    Protected(Address),
    /// (protocol, token)
    Limit(Address, Address),
    /// (protocol, token)
    Flow(Address, Address),
    /// (protocol, token)
    TrippedUntil(Address, Address),
    /// token
    Escrowed(Address),
    Claim(u64),
}

pub fn bump_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn bump(env: &Env, key: &DataKey) {
    env.storage()
        .persistent()
        .extend_ttl(key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn get_persistent<V: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>(
    env: &Env,
    key: &DataKey,
) -> Option<V> {
    let value = env.storage().persistent().get(key);
    if value.is_some() {
        bump(env, key);
    }
    value
}

fn set_persistent<V: soroban_sdk::IntoVal<Env, soroban_sdk::Val>>(
    env: &Env,
    key: &DataKey,
    value: &V,
) {
    env.storage().persistent().set(key, value);
    bump(env, key);
}

// ---------------------------------------------------------------- roles

pub fn admin(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Admin).unwrap()
}

pub fn set_admin(env: &Env, admin: &Address) {
    env.storage().instance().set(&DataKey::Admin, admin);
}

pub fn pending_admin(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::PendingAdmin)
}

pub fn set_pending_admin(env: &Env, admin: &Address) {
    env.storage().instance().set(&DataKey::PendingAdmin, admin);
}

pub fn clear_pending_admin(env: &Env) {
    env.storage().instance().remove(&DataKey::PendingAdmin);
}

pub fn guardian(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Guardian).unwrap()
}

pub fn set_guardian(env: &Env, guardian: &Address) {
    env.storage().instance().set(&DataKey::Guardian, guardian);
}

// ---------------------------------------------------------------- protected contracts

pub fn is_protected(env: &Env, protocol: &Address) -> bool {
    get_persistent(env, &DataKey::Protected(protocol.clone())).unwrap_or(false)
}

pub fn set_protected(env: &Env, protocol: &Address, enabled: bool) {
    let key = DataKey::Protected(protocol.clone());
    if enabled {
        set_persistent(env, &key, &true);
    } else {
        env.storage().persistent().remove(&key);
    }
}

// ---------------------------------------------------------------- limits and flows

pub fn limit(env: &Env, protocol: &Address, token: &Address) -> Option<Limit> {
    get_persistent(env, &DataKey::Limit(protocol.clone(), token.clone()))
}

pub fn set_limit(env: &Env, protocol: &Address, token: &Address, limit: &Limit) {
    set_persistent(env, &DataKey::Limit(protocol.clone(), token.clone()), limit);
}

pub fn remove_limit(env: &Env, protocol: &Address, token: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::Limit(protocol.clone(), token.clone()));
}

pub fn flow(env: &Env, protocol: &Address, token: &Address) -> Vec<Slot> {
    get_persistent(env, &DataKey::Flow(protocol.clone(), token.clone()))
        .unwrap_or_else(|| flow::empty(env))
}

pub fn set_flow(env: &Env, protocol: &Address, token: &Address, slots: &Vec<Slot>) {
    set_persistent(env, &DataKey::Flow(protocol.clone(), token.clone()), slots);
}

pub fn clear_flow(env: &Env, protocol: &Address, token: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::Flow(protocol.clone(), token.clone()));
}

pub fn tripped_until(env: &Env, protocol: &Address, token: &Address) -> u64 {
    get_persistent(env, &DataKey::TrippedUntil(protocol.clone(), token.clone())).unwrap_or(0)
}

pub fn set_tripped_until(env: &Env, protocol: &Address, token: &Address, until: u64) {
    let key = DataKey::TrippedUntil(protocol.clone(), token.clone());
    if until == 0 {
        env.storage().persistent().remove(&key);
    } else {
        set_persistent(env, &key, &until);
    }
}

// ---------------------------------------------------------------- escrow and claims

pub fn escrowed(env: &Env, token: &Address) -> i128 {
    get_persistent(env, &DataKey::Escrowed(token.clone())).unwrap_or(0)
}

pub fn set_escrowed(env: &Env, token: &Address, amount: i128) {
    let key = DataKey::Escrowed(token.clone());
    if amount == 0 {
        env.storage().persistent().remove(&key);
    } else {
        set_persistent(env, &key, &amount);
    }
}

pub fn next_claim_id(env: &Env) -> u64 {
    let id: u64 = env
        .storage()
        .instance()
        .get(&DataKey::NextClaimId)
        .unwrap_or(1);
    env.storage()
        .instance()
        .set(&DataKey::NextClaimId, &(id + 1));
    id
}

pub fn claim(env: &Env, id: u64) -> Option<Claim> {
    get_persistent(env, &DataKey::Claim(id))
}

pub fn set_claim(env: &Env, id: u64, claim: &Claim) {
    set_persistent(env, &DataKey::Claim(id), claim);
}

pub fn remove_claim(env: &Env, id: u64) {
    env.storage().persistent().remove(&DataKey::Claim(id));
}
