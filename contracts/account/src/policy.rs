//! What an authorization may do, depending on who signed it.

use sluice_window as window;
use soroban_sdk::{
    auth::{Context, ContractContext},
    crypto::Hash,
    symbol_short, Address, Bytes, Env, Symbol, TryFromVal, Val, Vec,
};

use crate::errors::AccountError;
use crate::events::AgentSpent;
use crate::storage;
use crate::types::{Budget, Signature};

/// Who signed an authorization.
pub enum Signers {
    /// The owner signed (alone or with an agent): anything is allowed.
    Owner,
    /// Only agents signed: the agent policy applies.
    AgentsOnly,
}

/// Checks that every signature is valid and from a known key, and works out
/// who signed. A signature that does not verify makes the host panic.
pub fn verify(
    env: &Env,
    payload: &Hash<32>,
    signatures: &Vec<Signature>,
) -> Result<Signers, AccountError> {
    if signatures.is_empty() || signatures.len() > 2 {
        return Err(AccountError::BadSignatureCount);
    }
    let owner = storage::owner(env);
    let message: Bytes = payload.to_bytes().into();
    let mut owner_signed = false;
    for sig in signatures.iter() {
        if sig.public_key == owner {
            owner_signed = true;
        } else if !storage::is_agent(env, &sig.public_key) {
            return Err(AccountError::UnknownSigner);
        }
        env.crypto()
            .ed25519_verify(&sig.public_key, &message, &sig.signature);
    }
    Ok(if owner_signed {
        Signers::Owner
    } else {
        Signers::AgentsOnly
    })
}

/// Checks every call an agents-only authorization covers, and records what
/// they spend. All of them must pass, or nothing is authorized.
pub fn check_agent_contexts(env: &Env, contexts: &Vec<Context>) -> Result<(), AccountError> {
    for context in contexts.iter() {
        match context {
            Context::Contract(call) => check_call(env, &call)?,
            // Agents never deploy contracts on the account's behalf.
            Context::CreateContractHostFn(_) | Context::CreateContractWithCtorHostFn(_) => {
                return Err(AccountError::NotAllowed)
            }
        }
    }
    Ok(())
}

fn check_call(env: &Env, call: &ContractContext) -> Result<(), AccountError> {
    let me = env.current_contract_address();
    if call.contract == me {
        // On the account itself, agents may only ask for a held payment.
        return if call.fn_name == symbol_short!("queue") {
            Ok(())
        } else {
            Err(AccountError::NotAllowed)
        };
    }
    if call.fn_name == symbol_short!("transfer") {
        let budget = storage::budget(env, &call.contract).ok_or(AccountError::NoBudget)?;
        return spend(env, &me, &call.contract, &budget, &call.args);
    }
    if moves_tokens_later(env, &call.fn_name) {
        return Err(AccountError::NotAllowed);
    }
    if storage::is_allowed(env, &call.contract) {
        Ok(())
    } else {
        Err(AccountError::NotAllowed)
    }
}

/// Token functions that let tokens leave without a `transfer` from the
/// account: an allowance spent later, or a burn. Refused on every contract.
fn moves_tokens_later(env: &Env, name: &Symbol) -> bool {
    *name == symbol_short!("approve")
        || *name == symbol_short!("burn")
        || *name == symbol_short!("burn_from")
        || *name == Symbol::new(env, "transfer_from")
}

/// Charges a `transfer(from, to, amount)` against the token's budget.
fn spend(
    env: &Env,
    me: &Address,
    token: &Address,
    budget: &Budget,
    args: &Vec<Val>,
) -> Result<(), AccountError> {
    if args.len() != 3 {
        return Err(AccountError::BadArguments);
    }
    let from = Address::try_from_val(env, &args.get_unchecked(0))
        .map_err(|_| AccountError::BadArguments)?;
    let amount =
        i128::try_from_val(env, &args.get_unchecked(2)).map_err(|_| AccountError::BadArguments)?;
    if from != *me {
        return Err(AccountError::NotAllowed);
    }
    if amount <= 0 {
        return Err(AccountError::InvalidAmount);
    }
    let now = env.ledger().timestamp();
    let width = window::bucket_width(budget.window);
    let mut slots = storage::flow(env, token);
    let spent = window::used(&slots, now, width)
        .checked_add(amount)
        .ok_or(AccountError::Overflow)?;
    if spent > budget.amount {
        return Err(AccountError::OverBudget);
    }
    window::record(&mut slots, now, width, amount).ok_or(AccountError::Overflow)?;
    storage::set_flow(env, token, &slots);
    AgentSpent {
        token: token.clone(),
        amount,
        spent,
        budget: budget.amount,
    }
    .publish(env);
    Ok(())
}
