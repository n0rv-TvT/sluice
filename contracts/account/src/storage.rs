use sluice_window::{self as window, Slot};
use soroban_sdk::{contracttype, Address, BytesN, Env, IntoVal, TryFromVal, Val, Vec};

use crate::types::{Budget, Payment};

/// Ledgers per day at 5-second ledgers (an upper bound on real ledger time).
const DAY_IN_LEDGERS: u32 = 17_280;
/// Entries are extended to this TTL when they fall below the threshold.
const TTL_EXTEND_TO: u32 = 60 * DAY_IN_LEDGERS;
const TTL_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    // Instance storage
    Owner,
    HoldPeriod,
    NextPaymentId,
    // Persistent storage
    Agent(BytesN<32>),
    /// token
    Budget(Address),
    /// token: what agents spent, per bucket
    Flow(Address),
    /// contract an agent may call
    Allowed(Address),
    Payment(u64),
}

pub fn bump_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn get<V: TryFromVal<Env, Val>>(env: &Env, key: &DataKey) -> Option<V> {
    let value = env.storage().persistent().get(key);
    if value.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(key, TTL_THRESHOLD, TTL_EXTEND_TO);
    }
    value
}

fn set<V: IntoVal<Env, Val>>(env: &Env, key: &DataKey, value: &V) {
    env.storage().persistent().set(key, value);
    env.storage()
        .persistent()
        .extend_ttl(key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn remove(env: &Env, key: &DataKey) {
    env.storage().persistent().remove(key);
}

pub fn owner(env: &Env) -> BytesN<32> {
    env.storage().instance().get(&DataKey::Owner).unwrap()
}

pub fn set_owner(env: &Env, key: &BytesN<32>) {
    env.storage().instance().set(&DataKey::Owner, key);
}

pub fn hold_period(env: &Env) -> u64 {
    env.storage().instance().get(&DataKey::HoldPeriod).unwrap()
}

pub fn set_hold_period(env: &Env, seconds: u64) {
    env.storage().instance().set(&DataKey::HoldPeriod, &seconds);
}

/// Returns a new payment id.
pub fn next_payment_id(env: &Env) -> u64 {
    let id: u64 = env
        .storage()
        .instance()
        .get(&DataKey::NextPaymentId)
        .unwrap_or(1);
    env.storage()
        .instance()
        .set(&DataKey::NextPaymentId, &(id + 1));
    id
}

pub fn is_agent(env: &Env, key: &BytesN<32>) -> bool {
    get::<bool>(env, &DataKey::Agent(key.clone())).unwrap_or(false)
}

pub fn set_agent(env: &Env, key: &BytesN<32>, enabled: bool) {
    let k = DataKey::Agent(key.clone());
    if enabled {
        set(env, &k, &true);
    } else {
        remove(env, &k);
    }
}

pub fn budget(env: &Env, token: &Address) -> Option<Budget> {
    get(env, &DataKey::Budget(token.clone()))
}

pub fn set_budget(env: &Env, token: &Address, budget: &Budget) {
    set(env, &DataKey::Budget(token.clone()), budget);
}

/// Removes the budget and what was spent against it.
pub fn remove_budget(env: &Env, token: &Address) {
    remove(env, &DataKey::Budget(token.clone()));
    remove(env, &DataKey::Flow(token.clone()));
}

pub fn flow(env: &Env, token: &Address) -> Vec<Slot> {
    get(env, &DataKey::Flow(token.clone())).unwrap_or_else(|| window::empty(env))
}

pub fn set_flow(env: &Env, token: &Address, slots: &Vec<Slot>) {
    set(env, &DataKey::Flow(token.clone()), slots);
}

pub fn is_allowed(env: &Env, contract: &Address) -> bool {
    get::<bool>(env, &DataKey::Allowed(contract.clone())).unwrap_or(false)
}

pub fn set_allowed(env: &Env, contract: &Address, allowed: bool) {
    let k = DataKey::Allowed(contract.clone());
    if allowed {
        set(env, &k, &true);
    } else {
        remove(env, &k);
    }
}

pub fn payment(env: &Env, id: u64) -> Option<Payment> {
    get(env, &DataKey::Payment(id))
}

pub fn set_payment(env: &Env, id: u64, payment: &Payment) {
    set(env, &DataKey::Payment(id), payment);
}

pub fn remove_payment(env: &Env, id: u64) {
    remove(env, &DataKey::Payment(id));
}
