//! The owner's settings, input validation and events (auth mocked).

use ed25519_dalek::SigningKey;
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Events as _},
    Address, Env, Event,
};

use super::{key, world, World, BUDGET, HOLD, START, UNIT, WINDOW};
use crate::events::{AgentSpent, BudgetSet, PaymentCancelled, PaymentExecuted, PaymentQueued};
use crate::{AccountError, Budget, SluiceAccount, MAX_DURATION};

fn assert_emitted<E: Event>(w: &World, event: E) {
    let expected = event.to_xdr(&w.env, &w.account.address);
    let all = w.env.events().all().filter_by_contract(&w.account.address);
    assert!(
        all.events().contains(&expected),
        "event not found: {expected:?}\nemitted: {all:?}"
    );
}

fn deploy_with_hold(hold: u64) {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let owner = key(&env, &SigningKey::from_bytes(&[1; 32]));
    env.register(SluiceAccount, (owner, hold));
}

#[test]
#[should_panic(expected = "Error(Contract, #10)")]
fn constructor_rejects_a_zero_hold_period() {
    deploy_with_hold(0);
}

#[test]
#[should_panic(expected = "Error(Contract, #10)")]
fn constructor_rejects_a_hold_period_over_30_days() {
    deploy_with_hold(MAX_DURATION + 1);
}

#[test]
fn budgets_are_validated() {
    let w = world();
    let bad = [
        Budget {
            amount: -1,
            window: WINDOW,
        },
        Budget {
            amount: UNIT,
            window: 11,
        },
        Budget {
            amount: UNIT,
            window: MAX_DURATION + 1,
        },
    ];
    for budget in bad {
        assert_eq!(
            w.account.try_set_budget(&w.xlm.address, &budget),
            Err(Ok(AccountError::InvalidBudget.into()))
        );
    }
    let budget = Budget {
        amount: 0,
        window: 12,
    };
    w.account.set_budget(&w.xlm.address, &budget);
    assert_emitted(
        &w,
        BudgetSet {
            token: w.xlm.address.clone(),
            budget,
        },
    );
}

#[test]
fn owner_and_agent_keys_stay_apart() {
    let w = world();
    assert_eq!(
        w.account.try_add_agent(&key(&w.env, &w.owner)),
        Err(Ok(AccountError::InvalidSigner.into()))
    );
    assert_eq!(
        w.account.try_set_owner(&key(&w.env, &w.agent)),
        Err(Ok(AccountError::InvalidSigner.into()))
    );
    let new_owner = key(&w.env, &SigningKey::from_bytes(&[8; 32]));
    w.account.set_owner(&new_owner);
    assert_eq!(w.account.owner(), new_owner);
}

#[test]
fn the_account_cannot_allow_itself() {
    let w = world();
    assert_eq!(
        w.account.try_set_allowed(&w.me(), &true),
        Err(Ok(AccountError::NotAllowed.into()))
    );
}

#[test]
fn hold_period_can_change_within_bounds() {
    let w = world();
    assert_eq!(w.account.hold_period(), HOLD);
    w.account.set_hold_period(&60);
    assert_eq!(w.account.hold_period(), 60);
    assert_eq!(
        w.account.try_set_hold_period(&0),
        Err(Ok(AccountError::InvalidDuration.into()))
    );
}

#[test]
fn queue_checks_its_input() {
    let w = world();
    let other = Address::generate(&w.env);
    assert_eq!(
        w.account.try_queue(&other, &w.shop, &UNIT),
        Err(Ok(AccountError::NoBudget.into()))
    );
    assert_eq!(
        w.account.try_queue(&w.xlm.address, &w.shop, &0),
        Err(Ok(AccountError::InvalidAmount.into()))
    );
    assert_eq!(
        w.account.try_cancel(&99),
        Err(Ok(AccountError::PaymentNotFound.into()))
    );
    assert_eq!(
        w.account.try_execute(&99),
        Err(Ok(AccountError::PaymentNotFound.into()))
    );
}

#[test]
fn spending_needs_a_budget() {
    let w = world();
    let other = Address::generate(&w.env);
    assert_eq!(
        w.account.try_spending(&other),
        Err(Ok(AccountError::NoBudget.into()))
    );
}

#[test]
fn queued_payments_emit_events() {
    let w = world();
    let a = w.account.queue(&w.xlm.address, &w.shop, &(100 * UNIT));
    assert_emitted(
        &w,
        PaymentQueued {
            id: a,
            token: w.xlm.address.clone(),
            to: w.shop.clone(),
            amount: 100 * UNIT,
            release_at: START + HOLD,
        },
    );
    let b = w.account.queue(&w.xlm.address, &w.attacker, &(900 * UNIT));
    assert_eq!(b, a + 1);
    w.account.cancel(&b);
    assert_emitted(&w, PaymentCancelled { id: b });
    w.pass_time(HOLD);
    w.account.execute(&a);
    assert_emitted(
        &w,
        PaymentExecuted {
            id: a,
            to: w.shop.clone(),
            amount: 100 * UNIT,
        },
    );
}

#[test]
fn agent_spending_emits_an_event() {
    let w = world();
    let pay = [w.call(
        &w.xlm.address,
        "transfer",
        w.transfer_args(&w.shop, 5 * UNIT),
    )];
    assert_eq!(w.check(&[&w.agent], &pay), Ok(()));
    assert_emitted(
        &w,
        AgentSpent {
            token: w.xlm.address.clone(),
            amount: 5 * UNIT,
            spent: 5 * UNIT,
            budget: BUDGET,
        },
    );
}
