#![no_std]
//! # Demo vault (DEMO ONLY, DELIBERATELY VULNERABLE)
//!
//! A minimal single-token vault that pays every outflow through the Sluice
//! breaker in hold mode. It exists to show the breaker containing an exploit,
//! so it contains one planted bug: [`DemoVault::rescue`] has no access check
//! and pays out the vault's whole balance, not just stray tokens.
//!
//! Do not deploy this contract with real funds.

use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, panic_with_error, token,
    Address, Env,
};

/// The one breaker function the vault needs. Declaring the interface keeps
/// the vault independent of the breaker crate.
#[contractclient(name = "BreakerClient")]
pub trait BreakerInterface {
    fn settle(
        env: Env,
        protocol: Address,
        token: Address,
        to: Address,
        amount: i128,
    ) -> Option<u64>;
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum VaultError {
    InvalidAmount = 1,
    InsufficientBalance = 2,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
enum DataKey {
    Token,
    Breaker,
    Total,
    Balance(Address),
}

const DAY_IN_LEDGERS: u32 = 17_280;
const TTL_EXTEND_TO: u32 = 60 * DAY_IN_LEDGERS;
const TTL_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;

#[contract]
pub struct DemoVault;

fn token_id(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Token).unwrap()
}

fn breaker_id(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Breaker).unwrap()
}

fn balance_of(env: &Env, owner: &Address) -> i128 {
    let key = DataKey::Balance(owner.clone());
    let balance: Option<i128> = env.storage().persistent().get(&key);
    if balance.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
    }
    balance.unwrap_or(0)
}

fn set_balance(env: &Env, owner: &Address, amount: i128) {
    let key = DataKey::Balance(owner.clone());
    env.storage().persistent().set(&key, &amount);
    env.storage()
        .persistent()
        .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn total(env: &Env) -> i128 {
    env.storage().instance().get(&DataKey::Total).unwrap_or(0)
}

fn bump_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

/// Every outflow goes through the breaker: send it the tokens, then settle.
/// Returns the claim id if the breaker held the payment.
fn pay(env: &Env, to: &Address, amount: i128) -> Option<u64> {
    let me = env.current_contract_address();
    let token = token_id(env);
    let breaker = breaker_id(env);
    token::TokenClient::new(env, &token).transfer(&me, &breaker, &amount);
    BreakerClient::new(env, &breaker).settle(&me, &token, to, &amount)
}

#[contractimpl]
impl DemoVault {
    pub fn __constructor(env: Env, token: Address, breaker: Address) {
        env.storage().instance().set(&DataKey::Token, &token);
        env.storage().instance().set(&DataKey::Breaker, &breaker);
        bump_instance(&env);
    }

    pub fn deposit(env: Env, from: Address, amount: i128) {
        from.require_auth();
        if amount <= 0 {
            panic_with_error!(&env, VaultError::InvalidAmount);
        }
        bump_instance(&env);
        token::TokenClient::new(&env, &token_id(&env)).transfer(
            &from,
            env.current_contract_address(),
            &amount,
        );
        set_balance(&env, &from, balance_of(&env, &from) + amount);
        env.storage()
            .instance()
            .set(&DataKey::Total, &(total(&env) + amount));
    }

    /// Withdraws `amount` of the owner's deposit to `to`. Returns `None` when
    /// paid at once, or the breaker's claim id when the payment is held.
    pub fn withdraw(env: Env, owner: Address, to: Address, amount: i128) -> Option<u64> {
        owner.require_auth();
        if amount <= 0 {
            panic_with_error!(&env, VaultError::InvalidAmount);
        }
        let balance = balance_of(&env, &owner);
        if balance < amount {
            panic_with_error!(&env, VaultError::InsufficientBalance);
        }
        bump_instance(&env);
        set_balance(&env, &owner, balance - amount);
        env.storage()
            .instance()
            .set(&DataKey::Total, &(total(&env) - amount));
        pay(&env, &to, amount)
    }

    /// Meant to let an operator send back tokens someone transferred to the
    /// vault by mistake (anything above the users' deposits).
    ///
    /// DELIBERATE DEMO BUG: there is no access check, and it does not limit
    /// `amount` to the excess, so anyone can drain the vault. This stands in
    /// for the kind of bug the breaker is there to contain.
    pub fn rescue(env: Env, to: Address, amount: i128) -> Option<u64> {
        if amount <= 0 {
            panic_with_error!(&env, VaultError::InvalidAmount);
        }
        bump_instance(&env);
        pay(&env, &to, amount)
    }

    pub fn balance(env: Env, owner: Address) -> i128 {
        balance_of(&env, &owner)
    }

    /// Sum of all user deposits (what the vault owes its users).
    pub fn total_deposits(env: Env) -> i128 {
        total(&env)
    }

    pub fn token(env: Env) -> Address {
        token_id(&env)
    }

    pub fn breaker(env: Env) -> Address {
        breaker_id(&env)
    }
}

#[cfg(test)]
mod test;
