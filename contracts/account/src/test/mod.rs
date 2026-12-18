//! Tests for Sluice Account.
//!
//! - `policy` calls `__check_auth` directly with chosen calls, to pin down
//!   what each signer may authorize.
//! - `flows` signs real authorization entries (with the same code as
//!   `tools/sign`) and runs payments, a swap and queued payments through the
//!   host, as on the network.
//! - `admin` covers the owner's settings, validation and events.

mod admin;
mod flows;
mod policy;

use core::sync::atomic::{AtomicI64, Ordering};
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    auth::{Context, ContractContext},
    testutils::{Address as _, EnvTestConfig, Ledger},
    token::{StellarAssetClient, TokenClient},
    xdr::{
        InvokeContractArgs, ScSymbol, ScVal, SorobanAddressCredentials, SorobanAuthorizationEntry,
        SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials,
    },
    Address, BytesN, Env, IntoVal, InvokeError, Symbol, TryFromVal, Val, Vec,
};

use crate::{AccountError, Budget, Signature, SluiceAccount, SluiceAccountClient};

pub const UNIT: i128 = 10_000_000;
pub const START: u64 = 1_000_000;
pub const HOLD: u64 = 3_600;
pub const BUDGET: i128 = 20 * UNIT;
pub const WINDOW: u64 = 3_600;

pub struct World<'a> {
    pub env: Env,
    pub account: SluiceAccountClient<'a>,
    pub xlm: TokenClient<'a>,
    pub owner: SigningKey,
    pub agent: SigningKey,
    pub shop: Address,
    pub attacker: Address,
}

pub fn key(env: &Env, signer: &SigningKey) -> BytesN<32> {
    BytesN::from_array(env, &signer.verifying_key().to_bytes())
}

/// An account holding 1 000 XLM whose agent may spend 20 XLM per hour.
/// Queued payments wait an hour. Auth is mocked until a test signs for real.
pub fn world() -> World<'static> {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.ledger().set_timestamp(START);
    env.ledger().set_sequence_number(1_000);
    env.mock_all_auths();

    let owner = SigningKey::from_bytes(&[1; 32]);
    let agent = SigningKey::from_bytes(&[2; 32]);
    let account = SluiceAccountClient::new(
        &env,
        &env.register(SluiceAccount, (key(&env, &owner), HOLD)),
    );
    let xlm = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    StellarAssetClient::new(&env, &xlm).mint(&account.address, &(1_000 * UNIT));
    account.add_agent(&key(&env, &agent));
    account.set_budget(
        &xlm,
        &Budget {
            amount: BUDGET,
            window: WINDOW,
        },
    );

    World {
        xlm: TokenClient::new(&env, &xlm),
        shop: Address::generate(&env),
        attacker: Address::generate(&env),
        env,
        account,
        owner,
        agent,
    }
}

static NONCE: AtomicI64 = AtomicI64::new(1);

impl World<'_> {
    pub fn me(&self) -> Address {
        self.account.address.clone()
    }

    pub fn args3(&self, a: Val, b: Val, c: Val) -> Vec<Val> {
        Vec::from_array(&self.env, [a, b, c])
    }

    /// `transfer(account, to, amount)` arguments.
    pub fn transfer_args(&self, to: &Address, amount: i128) -> Vec<Val> {
        self.args3(self.me().to_val(), to.to_val(), amount.into_val(&self.env))
    }

    pub fn call(&self, contract: &Address, name: &str, args: Vec<Val>) -> Context {
        Context::Contract(ContractContext {
            contract: contract.clone(),
            fn_name: Symbol::new(&self.env, name),
            args,
        })
    }

    pub fn contexts(&self, calls: &[Context]) -> Vec<Context> {
        let mut v = Vec::new(&self.env);
        for c in calls {
            v.push_back(c.clone());
        }
        v
    }

    /// Calls `__check_auth` directly, as if `signers` signed these calls.
    pub fn check(
        &self,
        signers: &[&SigningKey],
        calls: &[Context],
    ) -> Result<(), Result<AccountError, InvokeError>> {
        let payload = BytesN::from_array(&self.env, &[7; 32]);
        let mut signatures: Vec<Signature> = Vec::new(&self.env);
        for signer in signers {
            signatures.push_back(Signature {
                public_key: key(&self.env, signer),
                signature: BytesN::from_array(
                    &self.env,
                    &signer.sign(&payload.to_array()).to_bytes(),
                ),
            });
        }
        self.env.try_invoke_contract_check_auth::<AccountError>(
            &self.account.address,
            &payload,
            signatures.into_val(&self.env),
            &self.contexts(calls),
        )
    }

    pub fn spent(&self) -> i128 {
        self.account.spending(&self.xlm.address).spent
    }

    /// Signs `root` for the account with `signers`, as a wallet would, and
    /// gives the entry to the host: the next call that needs the account's
    /// authorization uses it, and `__check_auth` runs for real.
    pub fn authorize(&self, signers: &[&SigningKey], root: SorobanAuthorizedInvocation) {
        let mut entry = SorobanAuthorizationEntry {
            credentials: SorobanCredentials::Address(SorobanAddressCredentials {
                address: (&self.account.address).into(),
                nonce: NONCE.fetch_add(1, Ordering::Relaxed),
                signature_expiration_ledger: 0,
                signature: ScVal::Void,
            }),
            root_invocation: root,
        };
        let keys: std::vec::Vec<SigningKey> = signers.iter().map(|k| (*k).clone()).collect();
        sluice_sign::sign_entry(
            &mut entry,
            &self.env.ledger().network_id().to_array(),
            &keys,
            self.env.ledger().sequence() + 100,
        )
        .unwrap();
        self.env.set_auths(&[entry]);
    }

    /// One node of an authorization tree.
    pub fn invocation(
        &self,
        contract: &Address,
        name: &str,
        args: Vec<Val>,
        subs: std::vec::Vec<SorobanAuthorizedInvocation>,
    ) -> SorobanAuthorizedInvocation {
        let args: std::vec::Vec<ScVal> = args
            .iter()
            .map(|v| ScVal::try_from_val(&self.env, &v).unwrap())
            .collect();
        SorobanAuthorizedInvocation {
            function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                contract_address: contract.into(),
                function_name: ScSymbol(name.try_into().unwrap()),
                args: args.try_into().unwrap(),
            }),
            sub_invocations: subs.try_into().unwrap(),
        }
    }

    pub fn pass_time(&self, seconds: u64) {
        let now = self.env.ledger().timestamp();
        self.env.ledger().set_timestamp(now + seconds);
    }
}
