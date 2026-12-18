use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger, MockAuth, MockAuthInvoke},
    token::{StellarAssetClient, TokenClient},
    Address, Env, Val, Vec,
};

use crate::{Breaker, BreakerClient, Limit};

/// One XLM-like unit with 7 decimals.
pub const UNIT: i128 = 10_000_000;
pub const START: u64 = 1_000_000;

pub struct Setup<'a> {
    pub env: Env,
    pub breaker: BreakerClient<'a>,
    pub token: TokenClient<'a>,
    pub sac: StellarAssetClient<'a>,
    pub admin: Address,
    pub guardian: Address,
    /// A protected "protocol". In unit tests it is a plain address whose
    /// authorizations are mocked; the demo-vault tests use a real contract.
    pub protocol: Address,
}

pub fn limit_10pct() -> Limit {
    Limit {
        max_bps: 1_000,
        min_allowance: 50 * UNIT,
        window: 3_600,
        hold_period: 86_400,
        cooldown: 3_600,
    }
}

impl<'a> Setup<'a> {
    /// Breaker with a protected protocol holding `liquidity` and a 10 % per
    /// hour limit (floor 50 units).
    pub fn new(liquidity: i128) -> Self {
        // No snapshot files: they are slow to write and not checked in.
        let env = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        env.mock_all_auths();
        env.ledger().set_timestamp(START);

        let admin = Address::generate(&env);
        let guardian = Address::generate(&env);
        let protocol = Address::generate(&env);

        let issuer = Address::generate(&env);
        let asset = env.register_stellar_asset_contract_v2(issuer);
        let token = TokenClient::new(&env, &asset.address());
        let sac = StellarAssetClient::new(&env, &asset.address());

        let breaker_id = env.register(Breaker, (&admin, &guardian));
        let breaker = BreakerClient::new(&env, &breaker_id);

        breaker.set_protected(&protocol, &true);
        breaker.set_limit(&protocol, &token.address, &limit_10pct());
        if liquidity > 0 {
            sac.mint(&protocol, &liquidity);
        }

        Setup {
            env,
            breaker,
            token,
            sac,
            admin,
            guardian,
            protocol,
        }
    }

    /// What a protected contract does in hold mode: send to the breaker, then
    /// settle.
    pub fn outflow(&self, to: &Address, amount: i128) -> Option<u64> {
        self.token
            .transfer(&self.protocol, &self.breaker.address, &amount);
        self.breaker
            .settle(&self.protocol, &self.token.address, to, &amount)
    }

    pub fn advance(&self, seconds: u64) {
        let now = self.env.ledger().timestamp();
        self.env.ledger().set_timestamp(now + seconds);
    }

    pub fn user(&self) -> Address {
        Address::generate(&self.env)
    }

    pub fn now(&self) -> u64 {
        self.env.ledger().timestamp()
    }

    /// Sets a limit for the test token.
    pub fn set_limit(&self, limit: &Limit) {
        self.breaker
            .set_limit(&self.protocol, &self.token.address, limit);
    }

    /// Mints to the protocol (an inflow, e.g. a deposit).
    pub fn fund_protocol(&self, amount: i128) {
        self.sac.mint(&self.protocol, &amount);
    }

    /// From here on, only the given address's authorization for the next
    /// call is mocked; every other `require_auth` fails.
    pub fn only_auth(&self, who: &Address, fn_name: &'static str, args: Vec<Val>) {
        self.env.mock_auths(&[MockAuth {
            address: who,
            invoke: &MockAuthInvoke {
                contract: &self.breaker.address,
                fn_name,
                args,
                sub_invokes: &[],
            },
        }]);
    }
}
