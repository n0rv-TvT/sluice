#![no_std]
//! # Thin market (DEMO ONLY)
//!
//! A constant-product market for one pair of tokens, with no fee, used by the
//! YieldBlox replay. [`ThinMarket::price`] is the spot price of the reserves,
//! so in a market this thin one small trade moves it as far as the trader
//! wants. That is the failure behind the February 2026 YieldBlox drain on
//! Blend: a lending pool valued collateral at the latest price of a market
//! with almost no liquidity.
//!
//! Do not use this contract as a price source for anything real.

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, panic_with_error, token, Address, Env,
};

/// Prices are quote units per whole base token, scaled like a 7-decimal
/// Stellar asset: `PRICE_SCALE` means 1.0.
pub const PRICE_SCALE: i128 = 10_000_000;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum MarketError {
    InvalidAmount = 1,
    AlreadySeeded = 2,
    NotSeeded = 3,
    Slippage = 4,
    Overflow = 5,
}

#[contracttype]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reserves {
    pub base: i128,
    pub quote: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
enum DataKey {
    Base,
    Quote,
    Reserves,
}

const DAY_IN_LEDGERS: u32 = 17_280;
const TTL_EXTEND_TO: u32 = 60 * DAY_IN_LEDGERS;
const TTL_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;

#[contract]
pub struct ThinMarket;

fn get_address(env: &Env, key: &DataKey) -> Address {
    env.storage().instance().get(key).unwrap()
}

fn get_reserves(env: &Env) -> Reserves {
    env.storage()
        .instance()
        .get(&DataKey::Reserves)
        .unwrap_or_default()
}

fn save(env: &Env, reserves: &Reserves) {
    env.storage().instance().set(&DataKey::Reserves, reserves);
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn require_positive(env: &Env, amount: i128) {
    if amount <= 0 {
        panic_with_error!(env, MarketError::InvalidAmount);
    }
}

fn require_seeded(env: &Env) -> Reserves {
    let reserves = get_reserves(env);
    if reserves.base <= 0 || reserves.quote <= 0 {
        panic_with_error!(env, MarketError::NotSeeded);
    }
    reserves
}

/// Constant product with no fee: `out = reserve_out * in / (reserve_in + in)`.
fn amount_out(env: &Env, reserve_in: i128, reserve_out: i128, amount_in: i128) -> i128 {
    reserve_out
        .checked_mul(amount_in)
        .and_then(|n| reserve_in.checked_add(amount_in).map(|d| n / d))
        .unwrap_or_else(|| panic_with_error!(env, MarketError::Overflow))
}

#[contractimpl]
impl ThinMarket {
    /// `base` is the token being priced; `quote` is what it is priced in.
    pub fn __constructor(env: Env, base: Address, quote: Address) {
        env.storage().instance().set(&DataKey::Base, &base);
        env.storage().instance().set(&DataKey::Quote, &quote);
        save(&env, &Reserves::default());
    }

    /// Adds the first (and only) liquidity. Can be called once.
    pub fn seed(env: Env, provider: Address, base_amount: i128, quote_amount: i128) {
        provider.require_auth();
        require_positive(&env, base_amount);
        require_positive(&env, quote_amount);
        if get_reserves(&env) != Reserves::default() {
            panic_with_error!(&env, MarketError::AlreadySeeded);
        }
        let me = env.current_contract_address();
        token::TokenClient::new(&env, &get_address(&env, &DataKey::Base)).transfer(
            &provider,
            &me,
            &base_amount,
        );
        token::TokenClient::new(&env, &get_address(&env, &DataKey::Quote)).transfer(
            &provider,
            &me,
            &quote_amount,
        );
        save(
            &env,
            &Reserves {
                base: base_amount,
                quote: quote_amount,
            },
        );
    }

    /// Pays `quote_in` of the quote token for base tokens and returns how many
    /// base tokens the buyer got. Buying pushes the price up.
    pub fn buy(env: Env, buyer: Address, quote_in: i128, min_base_out: i128) -> i128 {
        buyer.require_auth();
        require_positive(&env, quote_in);
        let mut reserves = require_seeded(&env);
        let base_out = amount_out(&env, reserves.quote, reserves.base, quote_in);
        if base_out < min_base_out || base_out <= 0 {
            panic_with_error!(&env, MarketError::Slippage);
        }
        reserves.quote += quote_in;
        reserves.base -= base_out;
        save(&env, &reserves);
        let me = env.current_contract_address();
        token::TokenClient::new(&env, &get_address(&env, &DataKey::Quote))
            .transfer(&buyer, &me, &quote_in);
        token::TokenClient::new(&env, &get_address(&env, &DataKey::Base))
            .transfer(&me, &buyer, &base_out);
        base_out
    }

    /// Sells `base_in` base tokens and returns the quote tokens received.
    /// Selling pushes the price down.
    pub fn sell(env: Env, seller: Address, base_in: i128, min_quote_out: i128) -> i128 {
        seller.require_auth();
        require_positive(&env, base_in);
        let mut reserves = require_seeded(&env);
        let quote_out = amount_out(&env, reserves.base, reserves.quote, base_in);
        if quote_out < min_quote_out || quote_out <= 0 {
            panic_with_error!(&env, MarketError::Slippage);
        }
        reserves.base += base_in;
        reserves.quote -= quote_out;
        save(&env, &reserves);
        let me = env.current_contract_address();
        token::TokenClient::new(&env, &get_address(&env, &DataKey::Base))
            .transfer(&seller, &me, &base_in);
        token::TokenClient::new(&env, &get_address(&env, &DataKey::Quote))
            .transfer(&me, &seller, &quote_out);
        quote_out
    }

    /// Spot price: quote per whole base token, scaled by [`PRICE_SCALE`].
    /// This is all a naive oracle adapter reads.
    pub fn price(env: Env) -> i128 {
        let reserves = require_seeded(&env);
        reserves
            .quote
            .checked_mul(PRICE_SCALE)
            .map(|n| n / reserves.base)
            .unwrap_or_else(|| panic_with_error!(&env, MarketError::Overflow))
    }

    pub fn reserves(env: Env) -> Reserves {
        get_reserves(&env)
    }

    pub fn base(env: Env) -> Address {
        get_address(&env, &DataKey::Base)
    }

    pub fn quote(env: Env) -> Address {
        get_address(&env, &DataKey::Quote)
    }
}

#[cfg(test)]
mod test;
