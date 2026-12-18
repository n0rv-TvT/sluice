//! `__check_auth` called directly: who may authorize what.

use ed25519_dalek::SigningKey;
use soroban_sdk::{
    auth::{Context, CreateContractHostFnContext},
    testutils::Address as _,
    Address, BytesN, ContractExecutable, IntoVal, Val, Vec,
};

use super::{key, world, BUDGET, UNIT, WINDOW};
use crate::AccountError;

#[test]
fn owner_may_authorize_anything() {
    let w = world();
    let stranger = Address::generate(&w.env);
    let calls = [
        w.call(&w.me(), "set_budget", Vec::new(&w.env)),
        w.call(
            &w.xlm.address,
            "transfer",
            w.transfer_args(&w.attacker, 999 * UNIT),
        ),
        w.call(&w.xlm.address, "approve", Vec::new(&w.env)),
        w.call(&stranger, "anything", Vec::new(&w.env)),
    ];
    assert_eq!(w.check(&[&w.owner], &calls), Ok(()));
    // Owner payments do not use up the agents' budget.
    assert_eq!(w.spent(), 0);
}

#[test]
fn agent_spends_within_its_budget() {
    let w = world();
    let pay = |amount| [w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, amount))];
    assert_eq!(w.check(&[&w.agent], &pay(5 * UNIT)), Ok(()));
    assert_eq!(w.spent(), 5 * UNIT);
    assert_eq!(w.check(&[&w.agent], &pay(15 * UNIT)), Ok(()));
    assert_eq!(w.spent(), BUDGET);
    assert_eq!(
        w.check(&[&w.agent], &pay(1)),
        Err(Ok(AccountError::OverBudget))
    );
    let s = w.account.spending(&w.xlm.address);
    assert_eq!((s.budget, s.spent, s.remaining), (BUDGET, BUDGET, 0));
}

#[test]
fn one_payment_over_the_budget_is_refused_whole() {
    let w = world();
    let calls = [w.call(
        &w.xlm.address,
        "transfer",
        w.transfer_args(&w.attacker, BUDGET + 1),
    )];
    assert_eq!(
        w.check(&[&w.agent], &calls),
        Err(Ok(AccountError::OverBudget))
    );
    assert_eq!(w.spent(), 0);
}

#[test]
fn budget_comes_back_as_the_window_rolls() {
    let w = world();
    let pay = [w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, BUDGET))];
    assert_eq!(w.check(&[&w.agent], &pay), Ok(()));
    w.pass_time(WINDOW / 2);
    assert_eq!(
        w.check(&[&w.agent], &pay),
        Err(Ok(AccountError::OverBudget))
    );
    // Spending stays counted for at least a full window, and at most two
    // buckets (2 x 300 s) longer.
    w.pass_time(WINDOW / 2 + 600);
    assert_eq!(w.check(&[&w.agent], &pay), Ok(()));
}

#[test]
fn all_calls_must_pass_or_nothing_is_recorded() {
    let w = world();
    let calls = [
        w.call(
            &w.xlm.address,
            "transfer",
            w.transfer_args(&w.shop, 5 * UNIT),
        ),
        w.call(&w.xlm.address, "approve", Vec::new(&w.env)),
    ];
    assert_eq!(
        w.check(&[&w.agent], &calls),
        Err(Ok(AccountError::NotAllowed))
    );
    assert_eq!(w.spent(), 0);
}

#[test]
fn several_transfers_in_one_authorization_add_up() {
    let w = world();
    let t = |a| w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, a));
    assert_eq!(
        w.check(&[&w.agent], &[t(12 * UNIT), t(9 * UNIT)]),
        Err(Ok(AccountError::OverBudget))
    );
    assert_eq!(w.check(&[&w.agent], &[t(12 * UNIT), t(8 * UNIT)]), Ok(()));
    assert_eq!(w.spent(), BUDGET);
}

#[test]
fn agent_cannot_spend_a_token_without_a_budget() {
    let w = world();
    let other = Address::generate(&w.env);
    let calls = [w.call(&other, "transfer", w.transfer_args(&w.shop, 1))];
    assert_eq!(
        w.check(&[&w.agent], &calls),
        Err(Ok(AccountError::NoBudget))
    );
    // Even when the contract is allowed: `transfer` always needs a budget.
    w.account.set_allowed(&other, &true);
    assert_eq!(
        w.check(&[&w.agent], &calls),
        Err(Ok(AccountError::NoBudget))
    );
}

#[test]
fn agent_cannot_change_the_account() {
    let w = world();
    let empty = Vec::<Val>::new(&w.env);
    for name in [
        "add_agent",
        "remove_agent",
        "set_budget",
        "remove_budget",
        "set_allowed",
        "set_hold_period",
        "set_owner",
        "cancel",
        "execute",
    ] {
        let calls = [w.call(&w.me(), name, empty.clone())];
        assert_eq!(
            w.check(&[&w.agent], &calls),
            Err(Ok(AccountError::NotAllowed)),
            "{name}"
        );
    }
    let queue = [w.call(&w.me(), "queue", empty)];
    assert_eq!(w.check(&[&w.agent], &queue), Ok(()));
}

#[test]
fn agent_cannot_grant_allowances_or_burn_anywhere() {
    let w = world();
    let dex = Address::generate(&w.env);
    w.account.set_allowed(&dex, &true);
    for contract in [&w.xlm.address, &dex] {
        for name in ["approve", "transfer_from", "burn", "burn_from"] {
            let calls = [w.call(contract, name, Vec::new(&w.env))];
            assert_eq!(
                w.check(&[&w.agent], &calls),
                Err(Ok(AccountError::NotAllowed)),
                "{name}"
            );
        }
    }
}

#[test]
fn agent_calls_only_allowed_contracts() {
    let w = world();
    let dex = Address::generate(&w.env);
    let swap = [w.call(&dex, "swap", Vec::new(&w.env))];
    assert_eq!(
        w.check(&[&w.agent], &swap),
        Err(Ok(AccountError::NotAllowed))
    );
    w.account.set_allowed(&dex, &true);
    assert!(w.account.is_allowed(&dex));
    assert_eq!(w.check(&[&w.agent], &swap), Ok(()));
    w.account.set_allowed(&dex, &false);
    assert_eq!(
        w.check(&[&w.agent], &swap),
        Err(Ok(AccountError::NotAllowed))
    );
}

#[test]
fn agent_cannot_deploy_contracts() {
    let w = world();
    let deploy = Context::CreateContractHostFn(CreateContractHostFnContext {
        executable: ContractExecutable::Wasm(BytesN::from_array(&w.env, &[0; 32])),
        salt: BytesN::from_array(&w.env, &[1; 32]),
    });
    assert_eq!(
        w.check(&[&w.agent], core::slice::from_ref(&deploy)),
        Err(Ok(AccountError::NotAllowed))
    );
    assert_eq!(w.check(&[&w.owner], &[deploy]), Ok(()));
}

#[test]
fn transfer_arguments_are_checked() {
    let w = world();
    let xlm = &w.xlm.address;
    let short = Vec::from_array(&w.env, [w.me().to_val(), w.shop.to_val()]);
    assert_eq!(
        w.check(&[&w.agent], &[w.call(xlm, "transfer", short)]),
        Err(Ok(AccountError::BadArguments))
    );
    let not_amount = w.args3(w.me().to_val(), w.shop.to_val(), w.shop.to_val());
    assert_eq!(
        w.check(&[&w.agent], &[w.call(xlm, "transfer", not_amount)]),
        Err(Ok(AccountError::BadArguments))
    );
    let from_someone_else = w.args3(
        w.shop.to_val(),
        w.attacker.to_val(),
        (5 * UNIT).into_val(&w.env),
    );
    assert_eq!(
        w.check(&[&w.agent], &[w.call(xlm, "transfer", from_someone_else)]),
        Err(Ok(AccountError::NotAllowed))
    );
    for amount in [0, -5 * UNIT] {
        assert_eq!(
            w.check(
                &[&w.agent],
                &[w.call(xlm, "transfer", w.transfer_args(&w.shop, amount))]
            ),
            Err(Ok(AccountError::InvalidAmount))
        );
    }
}

#[test]
fn unknown_or_removed_keys_are_refused() {
    let w = world();
    let pay = [w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, UNIT))];
    let stranger = SigningKey::from_bytes(&[9; 32]);
    assert_eq!(
        w.check(&[&stranger], &pay),
        Err(Ok(AccountError::UnknownSigner))
    );
    // A stranger cannot ride along with the owner either.
    assert_eq!(
        w.check(&[&w.owner, &stranger], &pay),
        Err(Ok(AccountError::UnknownSigner))
    );
    w.account.remove_agent(&key(&w.env, &w.agent));
    assert!(!w.account.is_agent(&key(&w.env, &w.agent)));
    assert_eq!(
        w.check(&[&w.agent], &pay),
        Err(Ok(AccountError::UnknownSigner))
    );
}

#[test]
fn needs_one_or_two_signatures() {
    let w = world();
    let pay = [w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, UNIT))];
    assert_eq!(w.check(&[], &pay), Err(Ok(AccountError::BadSignatureCount)));
    assert_eq!(
        w.check(&[&w.agent, &w.owner, &w.agent], &pay),
        Err(Ok(AccountError::BadSignatureCount))
    );
    assert_eq!(w.check(&[&w.agent, &w.owner], &pay), Ok(()));
}

#[test]
fn a_forged_signature_fails() {
    let w = world();
    let pay = [w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, UNIT))];
    // The agent's public key, signed by someone else's private key.
    let forger = SigningKey::from_bytes(&[9; 32]);
    let payload = BytesN::from_array(&w.env, &[7; 32]);
    let mut sigs = Vec::new(&w.env);
    sigs.push_back(crate::Signature {
        public_key: key(&w.env, &w.agent),
        signature: BytesN::from_array(
            &w.env,
            &ed25519_dalek::Signer::sign(&forger, &payload.to_array()).to_bytes(),
        ),
    });
    let res = w.env.try_invoke_contract_check_auth::<AccountError>(
        &w.me(),
        &payload,
        sigs.into_val(&w.env),
        &w.contexts(&pay),
    );
    assert!(res.is_err());
    assert_eq!(w.spent(), 0);
}

#[test]
fn removing_a_budget_clears_its_spending() {
    let w = world();
    let pay = [w.call(&w.xlm.address, "transfer", w.transfer_args(&w.shop, BUDGET))];
    assert_eq!(w.check(&[&w.agent], &pay), Ok(()));
    w.account.remove_budget(&w.xlm.address);
    assert_eq!(w.account.budget(&w.xlm.address), None);
    assert_eq!(w.check(&[&w.agent], &pay), Err(Ok(AccountError::NoBudget)));
    w.account.set_budget(
        &w.xlm.address,
        &crate::Budget {
            amount: BUDGET,
            window: WINDOW,
        },
    );
    assert_eq!(w.spent(), 0);
}
