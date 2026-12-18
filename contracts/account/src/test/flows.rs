//! End to end, with real signatures: the host calls `__check_auth` with the
//! authorization entries a wallet would sign.

use sluice_demo_market::{ThinMarket, ThinMarketClient};
use soroban_sdk::{
    testutils::Address as _,
    token::{StellarAssetClient, TokenClient},
    Address, IntoVal, Vec,
};

use super::{key, world, World, BUDGET, HOLD, UNIT};
use crate::AccountError;

impl World<'_> {
    /// The agent (or `signers`) pays `to` from the account.
    fn pay(&self, signers: &[&ed25519_dalek::SigningKey], to: &Address, amount: i128) -> bool {
        let root = self.invocation(
            &self.xlm.address,
            "transfer",
            self.transfer_args(to, amount),
            std::vec![],
        );
        self.authorize(signers, root);
        self.xlm.try_transfer(&self.me(), to, &amount).is_ok()
    }

    /// The agent asks for a held payment.
    fn queue(&self, to: &Address, amount: i128) -> u64 {
        let args = self.args3(
            self.xlm.address.to_val(),
            to.to_val(),
            amount.into_val(&self.env),
        );
        let root = self.invocation(&self.me(), "queue", args, std::vec![]);
        self.authorize(&[&self.agent], root);
        self.account.queue(&self.xlm.address, to, &amount)
    }

    fn cancel_as(&self, signer: &ed25519_dalek::SigningKey, id: u64) -> bool {
        let args = Vec::from_array(&self.env, [id.into_val(&self.env)]);
        let root = self.invocation(&self.me(), "cancel", args, std::vec![]);
        self.authorize(&[signer], root);
        self.account.try_cancel(&id).is_ok()
    }
}

#[test]
fn agent_pays_a_shop_with_its_own_signature() {
    let w = world();
    assert!(w.pay(&[&w.agent], &w.shop, 5 * UNIT));
    assert_eq!(w.xlm.balance(&w.shop), 5 * UNIT);
    assert_eq!(w.spent(), 5 * UNIT);
}

#[test]
fn a_hijacked_agent_gets_at_most_what_is_left_of_its_budget() {
    let w = world();
    assert!(w.pay(&[&w.agent], &w.shop, 5 * UNIT));
    // Told by a poisoned prompt to empty the account.
    assert!(!w.pay(&[&w.agent], &w.attacker, 995 * UNIT));
    assert!(w.pay(&[&w.agent], &w.attacker, 15 * UNIT));
    assert!(!w.pay(&[&w.agent], &w.attacker, 1));
    assert_eq!(w.xlm.balance(&w.attacker), 15 * UNIT);
    assert_eq!(w.xlm.balance(&w.me()), 980 * UNIT);
}

#[test]
fn owner_and_agent_together_can_pay_more() {
    let w = world();
    assert!(!w.pay(&[&w.agent], &w.shop, 500 * UNIT));
    assert!(w.pay(&[&w.agent, &w.owner], &w.shop, 500 * UNIT));
    assert_eq!(w.xlm.balance(&w.shop), 500 * UNIT);
    // The co-signed payment does not use up the agent's budget.
    assert_eq!(w.spent(), 0);
}

#[test]
fn a_signature_for_one_payment_cannot_be_used_for_another() {
    let w = world();
    let root = w.invocation(
        &w.xlm.address,
        "transfer",
        w.transfer_args(&w.shop, 5 * UNIT),
        std::vec![],
    );
    w.authorize(&[&w.agent], root);
    // Signed: 5 XLM to the shop. Tried: 5 XLM to the attacker.
    assert!(w
        .xlm
        .try_transfer(&w.me(), &w.attacker, &(5 * UNIT))
        .is_err());
    assert_eq!(w.xlm.balance(&w.attacker), 0);
}

#[test]
fn the_budget_holds_inside_another_app() {
    let w = world();
    // A THIN/XLM market the owner lets the agent trade on.
    let maker = Address::generate(&w.env);
    let thin = w
        .env
        .register_stellar_asset_contract_v2(Address::generate(&w.env))
        .address();
    let market =
        ThinMarketClient::new(&w.env, &w.env.register(ThinMarket, (&thin, &w.xlm.address)));
    w.env.mock_all_auths();
    StellarAssetClient::new(&w.env, &thin).mint(&maker, &(1_000 * UNIT));
    StellarAssetClient::new(&w.env, &w.xlm.address).mint(&maker, &(1_000 * UNIT));
    market.seed(&maker, &(1_000 * UNIT), &(1_000 * UNIT));
    w.account.set_allowed(&market.address, &true);

    let buy = |amount: i128| {
        let pay_market = w.invocation(
            &w.xlm.address,
            "transfer",
            w.transfer_args(&market.address, amount),
            std::vec![],
        );
        let args = w.args3(
            w.me().to_val(),
            amount.into_val(&w.env),
            0_i128.into_val(&w.env),
        );
        let root = w.invocation(&market.address, "buy", args, std::vec![pay_market]);
        w.authorize(&[&w.agent], root);
        market.try_buy(&w.me(), &amount, &0).is_ok()
    };

    // The XLM the market pulls from the account counts against the budget,
    // although the agent only called `buy`.
    assert!(buy(15 * UNIT));
    assert_eq!(w.spent(), 15 * UNIT);
    assert!(TokenClient::new(&w.env, &thin).balance(&w.me()) > 0);
    assert!(!buy(10 * UNIT));
    assert!(buy(5 * UNIT));
    assert_eq!(w.spent(), BUDGET);
}

#[test]
fn a_queued_payment_waits_and_the_owner_can_cancel_it() {
    let w = world();
    let id = w.queue(&w.attacker, 900 * UNIT);
    let p = w.account.payment(&id).unwrap();
    assert_eq!(p.amount, 900 * UNIT);
    assert_eq!(p.release_at, super::START + HOLD);
    // Nothing moved yet, and nobody can execute it early.
    assert_eq!(w.xlm.balance(&w.me()), 1_000 * UNIT);
    assert_eq!(
        w.account.try_execute(&id),
        Err(Ok(AccountError::PaymentNotReady.into()))
    );
    // The hijacked agent cannot cancel or rush it; the owner cancels it.
    assert!(!w.cancel_as(&w.agent, id));
    assert!(w.cancel_as(&w.owner, id));
    assert_eq!(w.account.payment(&id), None);
    w.pass_time(HOLD);
    assert_eq!(
        w.account.try_execute(&id),
        Err(Ok(AccountError::PaymentNotFound.into()))
    );
    assert_eq!(w.xlm.balance(&w.attacker), 0);
}

#[test]
fn a_queued_payment_nobody_cancels_is_paid_after_the_hold() {
    let w = world();
    let id = w.queue(&w.shop, 100 * UNIT);
    w.pass_time(HOLD);
    // Anyone can execute it; it needs no signature.
    w.env.set_auths(&[]);
    w.account.execute(&id);
    assert_eq!(w.xlm.balance(&w.shop), 100 * UNIT);
    assert_eq!(w.account.payment(&id), None);
    // Queued payments do not use the budget.
    assert_eq!(w.spent(), 0);
}

#[test]
fn agent_cannot_raise_its_own_budget_or_add_keys() {
    let w = world();
    let budget = crate::Budget {
        amount: 1_000 * UNIT,
        window: 3_600,
    };
    let args = Vec::from_array(
        &w.env,
        [w.xlm.address.to_val(), budget.clone().into_val(&w.env)],
    );
    let root = w.invocation(&w.me(), "set_budget", args, std::vec![]);
    w.authorize(&[&w.agent], root);
    assert!(w.account.try_set_budget(&w.xlm.address, &budget).is_err());
    assert_eq!(w.account.budget(&w.xlm.address).unwrap().amount, BUDGET);

    let new_key = key(&w.env, &ed25519_dalek::SigningKey::from_bytes(&[5; 32]));
    let args = Vec::from_array(&w.env, [new_key.clone().into_val(&w.env)]);
    let root = w.invocation(&w.me(), "add_agent", args, std::vec![]);
    w.authorize(&[&w.agent], root.clone());
    assert!(w.account.try_add_agent(&new_key).is_err());
    // The owner can.
    w.authorize(&[&w.owner], root);
    w.account.add_agent(&new_key);
    assert!(w.account.is_agent(&new_key));
}
