use sluice_window as window;
use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contractimpl,
    crypto::Hash,
    panic_with_error, token, Address, BytesN, Env, Vec,
};

use crate::errors::AccountError;
use crate::events::{
    AgentAdded, AgentRemoved, AllowedSet, BudgetRemoved, BudgetSet, HoldPeriodSet, OwnerChanged,
    PaymentCancelled, PaymentExecuted, PaymentQueued,
};
use crate::policy::{self, Signers};
use crate::storage;
use crate::types::{Budget, Payment, Signature, Spending};

/// Longest budget window or hold period: 30 days.
pub const MAX_DURATION: u64 = 30 * 24 * 60 * 60;

#[contract]
pub struct SluiceAccount;

/// The account's own authorization. `__check_auth` decides who may give it:
/// the owner for everything, agents only for `queue`.
fn require_account(env: &Env) {
    env.current_contract_address().require_auth();
}

fn validate_hold_period(env: &Env, seconds: u64) {
    if seconds == 0 || seconds > MAX_DURATION {
        panic_with_error!(env, AccountError::InvalidDuration);
    }
}

#[contractimpl]
impl SluiceAccount {
    /// `owner` is the ed25519 public key of the person in charge.
    /// `hold_period` is how long a queued payment waits, in seconds.
    pub fn __constructor(env: Env, owner: BytesN<32>, hold_period: u64) {
        validate_hold_period(&env, hold_period);
        storage::set_owner(&env, &owner);
        storage::set_hold_period(&env, hold_period);
        storage::bump_instance(&env);
    }

    // ------------------------------------------------------------ owner only

    pub fn add_agent(env: Env, key: BytesN<32>) {
        require_account(&env);
        if key == storage::owner(&env) {
            panic_with_error!(&env, AccountError::InvalidSigner);
        }
        storage::set_agent(&env, &key, true);
        AgentAdded { key }.publish(&env);
    }

    pub fn remove_agent(env: Env, key: BytesN<32>) {
        require_account(&env);
        storage::set_agent(&env, &key, false);
        AgentRemoved { key }.publish(&env);
    }

    /// Lets agents spend `budget.amount` of `token` per rolling window.
    /// Spending already recorded in the window still counts.
    pub fn set_budget(env: Env, token: Address, budget: Budget) {
        require_account(&env);
        if budget.amount < 0 || budget.window < window::BUCKETS || budget.window > MAX_DURATION {
            panic_with_error!(&env, AccountError::InvalidBudget);
        }
        storage::set_budget(&env, &token, &budget);
        BudgetSet { token, budget }.publish(&env);
    }

    /// Agents can no longer spend `token` at all.
    pub fn remove_budget(env: Env, token: Address) {
        require_account(&env);
        storage::remove_budget(&env, &token);
        BudgetRemoved { token }.publish(&env);
    }

    /// Lets agents call `contract` (any function except the token functions
    /// that are always refused). Transfers it makes from the account still
    /// count against the budget.
    pub fn set_allowed(env: Env, contract: Address, allowed: bool) {
        require_account(&env);
        if contract == env.current_contract_address() {
            panic_with_error!(&env, AccountError::NotAllowed);
        }
        storage::set_allowed(&env, &contract, allowed);
        AllowedSet { contract, allowed }.publish(&env);
    }

    pub fn set_hold_period(env: Env, seconds: u64) {
        require_account(&env);
        validate_hold_period(&env, seconds);
        storage::set_hold_period(&env, seconds);
        HoldPeriodSet {
            hold_period: seconds,
        }
        .publish(&env);
    }

    pub fn set_owner(env: Env, key: BytesN<32>) {
        require_account(&env);
        if storage::is_agent(&env, &key) {
            panic_with_error!(&env, AccountError::InvalidSigner);
        }
        storage::set_owner(&env, &key);
        OwnerChanged { owner: key }.publish(&env);
    }

    /// Cancels a queued payment. The tokens never left the account.
    pub fn cancel(env: Env, id: u64) {
        require_account(&env);
        if storage::payment(&env, id).is_none() {
            panic_with_error!(&env, AccountError::PaymentNotFound);
        }
        storage::remove_payment(&env, id);
        PaymentCancelled { id }.publish(&env);
    }

    // ------------------------------------------------------- agents or owner

    /// Asks for a payment above the agents' budget. It waits for the hold
    /// period, during which the owner can cancel it. Returns its id.
    pub fn queue(env: Env, token: Address, to: Address, amount: i128) -> u64 {
        require_account(&env);
        if amount <= 0 {
            panic_with_error!(&env, AccountError::InvalidAmount);
        }
        if storage::budget(&env, &token).is_none() {
            panic_with_error!(&env, AccountError::NoBudget);
        }
        let release_at = env
            .ledger()
            .timestamp()
            .checked_add(storage::hold_period(&env))
            .unwrap_or_else(|| panic_with_error!(&env, AccountError::Overflow));
        let id = storage::next_payment_id(&env);
        storage::set_payment(
            &env,
            id,
            &Payment {
                token: token.clone(),
                to: to.clone(),
                amount,
                release_at,
            },
        );
        PaymentQueued {
            id,
            token,
            to,
            amount,
            release_at,
        }
        .publish(&env);
        id
    }

    // ---------------------------------------------------------------- anyone

    /// Pays a queued payment once its hold period has passed.
    pub fn execute(env: Env, id: u64) {
        let payment = storage::payment(&env, id)
            .unwrap_or_else(|| panic_with_error!(&env, AccountError::PaymentNotFound));
        if env.ledger().timestamp() < payment.release_at {
            panic_with_error!(&env, AccountError::PaymentNotReady);
        }
        storage::remove_payment(&env, id);
        token::TokenClient::new(&env, &payment.token).transfer(
            &env.current_contract_address(),
            &payment.to,
            &payment.amount,
        );
        PaymentExecuted {
            id,
            to: payment.to,
            amount: payment.amount,
        }
        .publish(&env);
    }

    // ----------------------------------------------------------------- views

    pub fn owner(env: Env) -> BytesN<32> {
        storage::owner(&env)
    }

    pub fn is_agent(env: Env, key: BytesN<32>) -> bool {
        storage::is_agent(&env, &key)
    }

    pub fn budget(env: Env, token: Address) -> Option<Budget> {
        storage::budget(&env, &token)
    }

    /// The agents' budget for `token`, what they spent in the current
    /// window and what is left.
    pub fn spending(env: Env, token: Address) -> Spending {
        let budget = storage::budget(&env, &token)
            .unwrap_or_else(|| panic_with_error!(&env, AccountError::NoBudget));
        let width = window::bucket_width(budget.window);
        let spent = window::used(
            &storage::flow(&env, &token),
            env.ledger().timestamp(),
            width,
        );
        Spending {
            budget: budget.amount,
            spent,
            remaining: (budget.amount - spent).max(0),
        }
    }

    pub fn is_allowed(env: Env, contract: Address) -> bool {
        storage::is_allowed(&env, &contract)
    }

    pub fn payment(env: Env, id: u64) -> Option<Payment> {
        storage::payment(&env, id)
    }

    pub fn hold_period(env: Env) -> u64 {
        storage::hold_period(&env)
    }
}

#[contractimpl]
impl CustomAccountInterface for SluiceAccount {
    type Signature = Vec<Signature>;
    type Error = AccountError;

    #[allow(non_snake_case)]
    fn __check_auth(
        env: Env,
        signature_payload: Hash<32>,
        signatures: Vec<Signature>,
        auth_contexts: Vec<Context>,
    ) -> Result<(), AccountError> {
        storage::bump_instance(&env);
        match policy::verify(&env, &signature_payload, &signatures)? {
            Signers::Owner => Ok(()),
            Signers::AgentsOnly => policy::check_agent_contexts(&env, &auth_contexts),
        }
    }
}
