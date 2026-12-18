//! End-to-end tests: the demo vault paying through a real breaker contract.

extern crate std;

use sluice_breaker::{Breaker, BreakerClient, ClaimStatus, Error as BreakerError, Limit};
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger, MockAuth, MockAuthInvoke},
    token::{StellarAssetClient, TokenClient},
    Address, Env, IntoVal,
};

use crate::{DemoVault, DemoVaultClient};

const UNIT: i128 = 10_000_000;
const START: u64 = 1_000_000;

struct World<'a> {
    env: Env,
    token: TokenClient<'a>,
    breaker: BreakerClient<'a>,
    vault: DemoVaultClient<'a>,
    guardian: Address,
    alice: Address,
    bob: Address,
    attacker: Address,
}

/// Alice deposited 1 000 and Bob 500. The vault may pay out 10 % of its
/// liquidity per hour (at least 50); held payments wait a day.
fn world() -> World<'static> {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.mock_all_auths();
    env.ledger().set_timestamp(START);

    let admin = Address::generate(&env);
    let guardian = Address::generate(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let attacker = Address::generate(&env);

    let asset = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let token = TokenClient::new(&env, &asset.address());
    let sac = StellarAssetClient::new(&env, &asset.address());

    let breaker = BreakerClient::new(&env, &env.register(Breaker, (&admin, &guardian)));
    let vault = DemoVaultClient::new(
        &env,
        &env.register(DemoVault, (&token.address, &breaker.address)),
    );
    breaker.set_protected(&vault.address, &true);
    breaker.set_limit(
        &vault.address,
        &token.address,
        &Limit {
            max_bps: 1_000,
            min_allowance: 50 * UNIT,
            window: 3_600,
            hold_period: 86_400,
            cooldown: 3_600,
        },
    );

    sac.mint(&alice, &(1_000 * UNIT));
    sac.mint(&bob, &(500 * UNIT));
    vault.deposit(&alice, &(1_000 * UNIT));
    vault.deposit(&bob, &(500 * UNIT));

    World {
        env,
        token,
        breaker,
        vault,
        guardian,
        alice,
        bob,
        attacker,
    }
}

#[test]
fn normal_withdrawal_is_paid_at_once() {
    let w = world();
    assert_eq!(w.vault.withdraw(&w.alice, &w.alice, &(100 * UNIT)), None);
    assert_eq!(w.token.balance(&w.alice), 100 * UNIT);
    assert_eq!(w.vault.balance(&w.alice), 900 * UNIT);
    assert_eq!(w.vault.total_deposits(), 1_400 * UNIT);
}

#[test]
fn exploit_is_contained() {
    let w = world();

    // Alice withdraws normally: 100 of the hour's 150 allowance.
    assert_eq!(w.vault.withdraw(&w.alice, &w.alice, &(100 * UNIT)), None);

    // The attacker finds the unprotected `rescue` and drains in steps.
    // 40 still fits the allowance and is lost.
    assert_eq!(w.vault.rescue(&w.attacker, &(40 * UNIT)), None);
    // The next steps exceed it: held, and the breaker trips.
    assert_eq!(w.vault.rescue(&w.attacker, &(500 * UNIT)), Some(1));
    assert_eq!(w.vault.rescue(&w.attacker, &(860 * UNIT)), Some(2));
    assert_eq!(w.token.balance(&w.attacker), 40 * UNIT);
    // The held 1 360 sits in the breaker's escrow, not with the attacker.
    assert_eq!(w.token.balance(&w.vault.address), 0);
    assert_eq!(w.breaker.escrowed(&w.token.address), 1_360 * UNIT);

    // The guardian freezes the attacker's claims, so they can never be paid
    // out after the hold period.
    w.breaker.freeze(&w.guardian, &1);
    w.breaker.freeze(&w.guardian, &2);
    assert_eq!(
        w.breaker.try_claim(&1),
        Err(Ok(BreakerError::ClaimFrozen.into()))
    );
    assert_eq!(w.breaker.get_claim(&2).unwrap().status, ClaimStatus::Frozen);

    // The admin sends the frozen funds back to the vault.
    w.breaker.refund(&1);
    w.breaker.refund(&2);
    assert_eq!(w.token.balance(&w.vault.address), 1_360 * UNIT);

    // The breaker is still tripped (cooldown), so Bob's withdrawal is held...
    w.env.ledger().set_timestamp(START + 1_000);
    assert_eq!(w.vault.withdraw(&w.bob, &w.bob, &(50 * UNIT)), Some(3));
    // ...and a day later anyone can pay it out to him.
    w.env.ledger().set_timestamp(START + 1_000 + 86_400);
    w.breaker.claim(&3);
    assert_eq!(w.token.balance(&w.bob), 50 * UNIT);

    assert_eq!(w.token.balance(&w.attacker), 40 * UNIT);
    assert_eq!(w.token.balance(&w.vault.address), 1_310 * UNIT);
    assert_eq!(w.breaker.escrowed(&w.token.address), 0);
    // Users are owed 1 350; the vault is 40 short (the attacker's take)
    // instead of 1 350 short.
    assert_eq!(w.vault.total_deposits(), 1_350 * UNIT);
}

#[test]
fn single_full_drain_gets_nothing() {
    let w = world();
    assert_eq!(w.vault.rescue(&w.attacker, &(1_500 * UNIT)), Some(1));
    assert_eq!(w.token.balance(&w.attacker), 0);
}

#[test]
fn unprotected_vault_cannot_pay_out() {
    // Sluice fails closed: a vault the breaker does not know cannot move
    // funds, and the whole withdrawal reverts.
    let w = world();
    w.breaker.set_protected(&w.vault.address, &false);
    assert!(w.vault.try_withdraw(&w.alice, &w.alice, &UNIT).is_err());
    assert_eq!(w.vault.balance(&w.alice), 1_000 * UNIT);
    assert_eq!(w.token.balance(&w.vault.address), 1_500 * UNIT);
}

#[test]
fn vault_authorizes_its_own_calls_to_the_token_and_breaker() {
    // Only Alice's authorization is provided; the vault's transfer to the
    // breaker and its call to `settle` are authorized because the vault
    // itself makes them.
    let w = world();
    let amount = 10 * UNIT;
    w.env.mock_auths(&[MockAuth {
        address: &w.alice,
        invoke: &MockAuthInvoke {
            contract: &w.vault.address,
            fn_name: "withdraw",
            args: (w.alice.clone(), w.alice.clone(), amount).into_val(&w.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(w.vault.withdraw(&w.alice, &w.alice, &amount), None);
    assert_eq!(w.token.balance(&w.alice), amount);
}

#[test]
fn withdraw_needs_the_owners_authorization() {
    let w = world();
    let amount = 10 * UNIT;
    w.env.mock_auths(&[MockAuth {
        address: &w.attacker,
        invoke: &MockAuthInvoke {
            contract: &w.vault.address,
            fn_name: "withdraw",
            args: (w.alice.clone(), w.attacker.clone(), amount).into_val(&w.env),
            sub_invokes: &[],
        },
    }]);
    assert!(w
        .vault
        .try_withdraw(&w.alice, &w.attacker, &amount)
        .is_err());
}

#[test]
fn withdraw_more_than_deposited_fails() {
    let w = world();
    assert!(w.vault.try_withdraw(&w.bob, &w.bob, &(501 * UNIT)).is_err());
}
