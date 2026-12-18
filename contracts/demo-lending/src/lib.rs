#![no_std]
//! # Demo lending pool (DEMO ONLY)
//!
//! A minimal over-collateralised lending pool for replaying the February 2026
//! YieldBlox drain. Lenders supply one asset; borrowers post a collateral
//! token and borrow up to `ltv_bps` of its value.
//!
//! The pool values collateral through an oracle that returns the latest price
//! of a thin market, with no median, no staleness check and no sanity bounds.
//! That is the misconfiguration behind the YieldBlox drain on Blend. This is
//! not Blend's code: it leaves out interest, repayment and liquidation, and
//! keeps only what the replay needs.
//!
//! Every loan and withdrawal leaves through `pay`. A pool deployed without a
//! breaker pays the receiver directly. A pool deployed with one sends the
//! tokens to the Sluice breaker and settles in hold mode. The replay deploys
//! one of each and runs the same attack on both.

use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, panic_with_error, token,
    Address, Env,
};

/// Oracle prices are quote units per whole collateral token, scaled by 10^7.
pub const PRICE_SCALE: i128 = 10_000_000;
const MAX_BPS: u32 = 10_000;

/// The one breaker function the pool needs (see `sluice-breaker`).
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

/// The oracle: anything with a `price()` view. The replay points it at a
/// thin market's spot price, which is exactly the mistake being replayed.
#[contractclient(name = "PriceClient")]
pub trait PriceSource {
    fn price(env: Env) -> i128;
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum PoolError {
    InvalidAmount = 1,
    InvalidConfig = 2,
    InsufficientCollateral = 3,
    InsufficientLiquidity = 4,
    InsufficientSupply = 5,
    Overflow = 6,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    /// Token borrowers post as collateral.
    pub collateral: Address,
    /// Token lenders supply and borrowers borrow.
    pub asset: Address,
    /// Price source for the collateral, in units of `asset`.
    pub oracle: Address,
    /// Sluice breaker that every outflow goes through, if any.
    pub breaker: Option<Address>,
    /// Loan-to-value limit in basis points.
    pub ltv_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
enum DataKey {
    Config,
    Supplied(Address),
    Collateral(Address),
    Debt(Address),
}

const DAY_IN_LEDGERS: u32 = 17_280;
const TTL_EXTEND_TO: u32 = 60 * DAY_IN_LEDGERS;
const TTL_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;

#[contract]
pub struct DemoLending;

fn config(env: &Env) -> Config {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
    env.storage().instance().get(&DataKey::Config).unwrap()
}

fn read(env: &Env, key: &DataKey) -> i128 {
    let value: Option<i128> = env.storage().persistent().get(key);
    if value.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(key, TTL_THRESHOLD, TTL_EXTEND_TO);
    }
    value.unwrap_or(0)
}

fn write(env: &Env, key: &DataKey, value: i128) {
    env.storage().persistent().set(key, &value);
    env.storage()
        .persistent()
        .extend_ttl(key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn require_positive(env: &Env, amount: i128) {
    if amount <= 0 {
        panic_with_error!(env, PoolError::InvalidAmount);
    }
}

fn add(env: &Env, a: i128, b: i128) -> i128 {
    a.checked_add(b)
        .unwrap_or_else(|| panic_with_error!(env, PoolError::Overflow))
}

/// Value of `amount` collateral in the borrowed asset, at the oracle's price.
fn value_of(env: &Env, cfg: &Config, amount: i128) -> i128 {
    let price = PriceClient::new(env, &cfg.oracle).price();
    amount
        .checked_mul(price)
        .map(|n| n / PRICE_SCALE)
        .unwrap_or_else(|| panic_with_error!(env, PoolError::Overflow))
}

fn limit_of(env: &Env, cfg: &Config, user: &Address) -> i128 {
    let value = value_of(env, cfg, read(env, &DataKey::Collateral(user.clone())));
    value
        .checked_mul(i128::from(cfg.ltv_bps))
        .map(|n| n / i128::from(MAX_BPS))
        .unwrap_or_else(|| panic_with_error!(env, PoolError::Overflow))
}

/// Sends `amount` of the asset to `to`: directly, or through the breaker.
/// Returns the breaker's claim id if it held the payment.
fn pay(env: &Env, cfg: &Config, to: &Address, amount: i128) -> Option<u64> {
    let me = env.current_contract_address();
    let asset = token::TokenClient::new(env, &cfg.asset);
    match &cfg.breaker {
        None => {
            asset.transfer(&me, to, &amount);
            None
        }
        Some(breaker) => {
            asset.transfer(&me, breaker, &amount);
            BreakerClient::new(env, breaker).settle(&me, &cfg.asset, to, &amount)
        }
    }
}

#[contractimpl]
impl DemoLending {
    pub fn __constructor(
        env: Env,
        collateral: Address,
        asset: Address,
        oracle: Address,
        breaker: Option<Address>,
        ltv_bps: u32,
    ) {
        if ltv_bps == 0 || ltv_bps > MAX_BPS || collateral == asset {
            panic_with_error!(&env, PoolError::InvalidConfig);
        }
        let cfg = Config {
            collateral,
            asset,
            oracle,
            breaker,
            ltv_bps,
        };
        env.storage().instance().set(&DataKey::Config, &cfg);
        env.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
    }

    /// A lender adds `amount` of the asset to the pool.
    pub fn supply(env: Env, lender: Address, amount: i128) {
        lender.require_auth();
        require_positive(&env, amount);
        let cfg = config(&env);
        token::TokenClient::new(&env, &cfg.asset).transfer(
            &lender,
            env.current_contract_address(),
            &amount,
        );
        let key = DataKey::Supplied(lender);
        write(&env, &key, add(&env, read(&env, &key), amount));
    }

    /// A lender takes back up to what they supplied. Returns the breaker's
    /// claim id if the payment is held.
    pub fn withdraw(env: Env, lender: Address, to: Address, amount: i128) -> Option<u64> {
        lender.require_auth();
        require_positive(&env, amount);
        let cfg = config(&env);
        let key = DataKey::Supplied(lender);
        let supplied = read(&env, &key);
        if supplied < amount {
            panic_with_error!(&env, PoolError::InsufficientSupply);
        }
        let available =
            token::TokenClient::new(&env, &cfg.asset).balance(&env.current_contract_address());
        if available < amount {
            panic_with_error!(&env, PoolError::InsufficientLiquidity);
        }
        write(&env, &key, supplied - amount);
        pay(&env, &cfg, &to, amount)
    }

    /// A borrower posts `amount` of the collateral token.
    pub fn deposit_collateral(env: Env, user: Address, amount: i128) {
        user.require_auth();
        require_positive(&env, amount);
        let cfg = config(&env);
        token::TokenClient::new(&env, &cfg.collateral).transfer(
            &user,
            env.current_contract_address(),
            &amount,
        );
        let key = DataKey::Collateral(user);
        write(&env, &key, add(&env, read(&env, &key), amount));
    }

    /// Borrows `amount` of the asset against the user's collateral, valued at
    /// the oracle's current price. Returns the breaker's claim id if the
    /// payment is held.
    pub fn borrow(env: Env, user: Address, to: Address, amount: i128) -> Option<u64> {
        user.require_auth();
        require_positive(&env, amount);
        let cfg = config(&env);
        let key = DataKey::Debt(user.clone());
        let debt = add(&env, read(&env, &key), amount);
        if debt > limit_of(&env, &cfg, &user) {
            panic_with_error!(&env, PoolError::InsufficientCollateral);
        }
        let available =
            token::TokenClient::new(&env, &cfg.asset).balance(&env.current_contract_address());
        if available < amount {
            panic_with_error!(&env, PoolError::InsufficientLiquidity);
        }
        write(&env, &key, debt);
        pay(&env, &cfg, &to, amount)
    }

    /// The oracle's current collateral price (quote per token, 7 decimals).
    pub fn price(env: Env) -> i128 {
        PriceClient::new(&env, &config(&env).oracle).price()
    }

    /// Value of the user's collateral at the oracle's price.
    pub fn collateral_value(env: Env, user: Address) -> i128 {
        let cfg = config(&env);
        value_of(&env, &cfg, read(&env, &DataKey::Collateral(user)))
    }

    /// How much more the user may borrow at the oracle's price.
    pub fn borrow_limit(env: Env, user: Address) -> i128 {
        let cfg = config(&env);
        let limit = limit_of(&env, &cfg, &user);
        (limit - read(&env, &DataKey::Debt(user))).max(0)
    }

    pub fn supplied(env: Env, lender: Address) -> i128 {
        read(&env, &DataKey::Supplied(lender))
    }

    pub fn collateral(env: Env, user: Address) -> i128 {
        read(&env, &DataKey::Collateral(user))
    }

    pub fn debt(env: Env, user: Address) -> i128 {
        read(&env, &DataKey::Debt(user))
    }

    pub fn config(env: Env) -> Config {
        config(&env)
    }
}

#[cfg(test)]
mod test;
