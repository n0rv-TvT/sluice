# Sluice: an outflow circuit breaker for Soroban

**When a Soroban protocol gets exploited, Sluice makes sure the attacker leaves
with a slice, not the vault.**

Sluice is a Soroban contract that caps how fast a token can leave a protocol,
for example 10 % of its liquidity per hour. Payments inside the cap go through
at once. The first payment over the cap trips the breaker. That payment, and
every payment after it until the cooldown ends, is held in escrow. The team
then has a hold period to freeze what the attacker took and send it back.
Honest users still get paid after the hold period.

It works whatever the bug is: a missing access check, a logic error or a
manipulated oracle. It needs no oracle, no off-chain monitor and no prediction
of how the protocol will be attacked.

Built for [Stellar Hacks: Full Orbit](https://dorahacks.io/hackathon/stellar-hacks-full-orbit)
on Protocol 30 with soroban-sdk 30.0.0 and Stellar CLI 30.0.1. Everything here
was written during the hackathon (December 2026).

## Why

On 22 February 2026 the YieldBlox pool on Blend was drained of about $10M
through a manipulated oracle price
([BlockSec](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain),
[Halborn](https://www.halborn.com/blog/post/explained-the-yieldblox-hack-february-2026)).
Like most DeFi exploits, it took minutes; no team can react that fast.
Oracle guards stop that one bug class. A rate limit on outflows caps the
damage of every bug class, including the ones nobody has thought of yet. On
Ethereum this idea is known as ERC-7265. Sluice brings it to Soroban, with a
role design and escrow flow of its own.

## Who it is for

- **Soroban protocol teams** that hold pooled funds: lending pools, vaults,
  bridges, DEX treasuries, DAO treasuries. Integrating takes two lines per
  outflow.
- **Auditors and security teams**, as a defense-in-depth recommendation that
  limits the impact of bugs an audit misses.
- **Users**, who can check on chain that a protocol's outflows are limited.

## See it work (testnet)

`./scripts/demo.sh` deploys a fresh breaker and a demo vault holding 1 500
XLM. The vault's `rescue()` function has a planted bug: anyone can call it and
take everything. The attacker tries to take 1 400 XLM and gets **40 XLM**
(excerpt of a real run, links and some lines cut):

```
== 6. Alice withdraws 100 XLM (normal use)
   events: transfer, transfer, outflow_sent
   paid at once
   breaker: open | allowance 150.00 XLM | sent this window 100.00 XLM | in escrow 0.00 XLM

== 7. The attacker finds the rescue() bug and drains the vault in steps
   Step 1: take 40 XLM
   paid at once
   Step 2: take 500 XLM
   events: transfer, tripped, outflow_held
   held by the breaker as claim #1
   Step 3: take the remaining 860 XLM
   held by the breaker as claim #2
   breaker: TRIPPED until 14:07:20Z | allowance 50.00 XLM | sent this window 140.00 XLM | in escrow 1360.00 XLM
   vault balance: 0.00 XLM

== 8. The guardian (on-call key) freezes the attacker's claims
   events: claim_frozen

== 9. What the guardian and the attacker cannot do
   The guardian tries to move the frozen funds itself:
   rejected: the contract requires the admin's signature, which this key cannot give
   The attacker tries to collect a frozen claim:
   rejected: ClaimFrozen (contract error #10)

== 10. The admin sends the frozen funds back to the vault
   vault balance: 1360.00 XLM

== 11. Bob withdraws 50 XLM while the breaker is still tripped
   held by the breaker as claim #3
   Too early now:
   rejected: ClaimNotReady (contract error #9)
   Waiting 70s for the hold period (plus a few ledgers) ...
   Bob received 50.00 XLM (Alice paid the fee; anyone can)

== 12. Result
   The attacker tried to take 1 400 XLM and got 40.00 XLM.
```

### Deployed contracts and transactions

Recorded run, 2026-12-18 13:06Z (full list with all 16 hashes: [`deployments/testnet.json`](deployments/testnet.json)):

| What | ID / transaction |
| --- | --- |
| Breaker contract | [`CDCNV46BUISS2YKX2EXB5AC4SOC36Z77QNQSTWI2O24FGPRXWEKTKX7G`](https://stellar.expert/explorer/testnet/contract/CDCNV46BUISS2YKX2EXB5AC4SOC36Z77QNQSTWI2O24FGPRXWEKTKX7G) |
| Demo vault contract | [`CBAODZNRZUM3YOJQOI6MOV4TL7XTUHQKPMEXA7Z3KAMU4JKMYNLK36F2`](https://stellar.expert/explorer/testnet/contract/CBAODZNRZUM3YOJQOI6MOV4TL7XTUHQKPMEXA7Z3KAMU4JKMYNLK36F2) |
| Token (native XLM contract) | `CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC` |
| Admin sets the limit | [`de71a903e5…`](https://stellar.expert/explorer/testnet/tx/de71a903e513fd16b27e0750f756eed85aee72f599117ce78e284cc65c89a427) |
| Alice withdraws 100 XLM, paid at once | [`51e6f45f71…`](https://stellar.expert/explorer/testnet/tx/51e6f45f71c6d1362b705c3f2b4e0569ff0557bdecba277df4e4517176e31507) |
| Attacker takes 40 XLM, paid (inside the allowance) | [`0c6321d6e8…`](https://stellar.expert/explorer/testnet/tx/0c6321d6e842217bfbcc1d6160cbb40fcf0bfb2ed84ebf125d14f291e0518f16) |
| Attacker tries 500 XLM: held, breaker trips | [`e9df2fb90a…`](https://stellar.expert/explorer/testnet/tx/e9df2fb90ae8f1f37ad687a0282797250e97642f610f93259fec398cf6424d8b) |
| Attacker tries 860 XLM: held | [`37194f0726…`](https://stellar.expert/explorer/testnet/tx/37194f07262a062ab436c6c40c44eeb636f90d787cf451064cb9ff004feca327) |
| Guardian freezes claim #1 | [`1eae8da02f…`](https://stellar.expert/explorer/testnet/tx/1eae8da02fd06837fc8b34f3a42316c968a3d72ee1afe45d5c2c725996ede912) |
| Admin refunds claim #1 to the vault | [`5752f9271b…`](https://stellar.expert/explorer/testnet/tx/5752f9271b0f715fcb22b113219f0e21cb5112ee0b9876464a9ee0a20e2ef317) |
| Bob withdraws 50 XLM while tripped: held | [`24f47bd572…`](https://stellar.expert/explorer/testnet/tx/24f47bd57255b1298eda4b19ab0c4fc05a1dcfc36c4ad0e6d1e686eeb9861352) |
| Anyone pays out Bob's claim after the hold period | [`d27486a103…`](https://stellar.expert/explorer/testnet/tx/d27486a1034f03f3fef666591e593be29bb3b364c2abb54310c10ba038da3967) |

The attacker's loot account `GBIXOEIGRXD2RXNHBMY5R5N662US2GUQZJQM3TA5HU4QYX6X6NND7QBR`
ended with 10 040 XLM: 10 000 from friendbot plus the 40 it got out.
If testnet has been reset since, these IDs are gone; run the demo to get
fresh ones.

Every demo run deploys its own fresh contracts and writes their IDs and
transaction hashes to `deployments/last-run.json`, so you can verify your own
run on [stellar.expert](https://stellar.expert/explorer/testnet).

## How to run

Prerequisites:

- Rust (stable) with the `wasm32v1-none` target. With rustup, the
  `rust-toolchain.toml` in this repo installs the target for you.
- [Stellar CLI](https://developers.stellar.org/docs/tools/cli) 30.0.1
- bash (Linux, macOS or WSL) and internet access to the testnet RPC and
  friendbot. No accounts, keys or environment variables are needed.

```bash
git clone https://github.com/n0rv-TvT/sluice && cd sluice
cargo test              # 67 tests, about a minute on first build
./scripts/demo.sh       # the one command: build, deploy to testnet, replay the exploit (3 to 4 min)
```

Optional: `SLUICE_HOLD_SECONDS=120 ./scripts/demo.sh` changes the hold period
(default 60 s). `./scripts/demo.sh --no-build` reuses `target/wasm/`.

### Watch it live

`dashboard/index.html` is a live view of a breaker, drawn as a waterworks
control panel. The vault is a reservoir and the breaker is a sluice gate. Held
outflows collect in an escrow basin, and a gauge staff shows what was sent this
window against the limit. Below that are the claims, with their countdowns, and
a plain-language log of every breaker event, linked to its transaction.

Right after deploying, the demo prints a `file://` link to the dashboard for
its own contracts. Open it in any browser and watch the gate drop when the
attacker strikes. `./scripts/demo.sh --watch` waits for you to press Enter
before the exploit starts. Opened without a link, the dashboard shows the
recorded run below.

It needs no install or build. It loads the
[Stellar JS SDK](https://github.com/stellar/js-stellar-sdk) 17.4.0 from
jsDelivr, pinned with a subresource-integrity hash, and reads testnet through
the public RPC. It only simulates view calls and never signs anything. If
your browser blocks pages opened from disk, serve the folder instead:
`python3 -m http.server -d dashboard 8000`, then open
`http://localhost:8000/?breaker=…&vault=…&token=…`.

The demo creates throwaway testnet accounts funded by friendbot. Their keys
are stored in `.sluice-cli/` (gitignored), and are replaced on every run.

## How it works

### Integrating (hold mode)

Instead of paying a user directly, the protected contract sends the tokens to
the breaker and calls `settle` in the same transaction:

```rust
token.transfer(&me, &breaker, &amount);
let held: Option<u64> = BreakerClient::new(&env, &breaker).settle(&me, &token_id, &to, &amount);
// None: `to` was paid. Some(id): held as claim `id`.
```

`settle` checks that it really received the tokens (on top of what it already
escrows), so a protected contract cannot spend escrowed funds. See
`contracts/demo-vault/src/lib.rs` for a complete example.

**Check mode**, for contracts that cannot route funds through the breaker:
call `breaker.check(&me, &token, &amount)` before paying. Over the limit it
fails, and the whole transaction reverts.

### The limit

Per protected contract and token:

```
allowance per window = max(min_allowance, reference * max_bps / 10 000)
reference            = protected contract's balance before the outflow
                       + what it already sent during the window
```

`reference` is roughly the liquidity at the start of the window, so draining
does not shrink the cap as you go. The window is a rolling window of 12
buckets plus one spare: an outflow counts for at least `window` seconds, and
storage stays the same size however many payments there are. A property test
checks that no window of `window` seconds ever pays more than the cap, for
random sequences of outflows, inflows, waits and claims.

### Roles

| Who | Can | Cannot |
| --- | --- | --- |
| **Admin** (governance, ideally a multisig) | set limits, protect contracts, release a claim, refund a claim to its source, reset a trip, replace the guardian, hand over admin (two steps) | send a claim anywhere except its recipient or its source contract |
| **Guardian** (on-call key or monitoring bot) | trip the breaker, freeze a claim | move any funds, release, refund, reset, change limits |
| **Anyone** | pay out an unfrozen claim to its recipient after the hold period | choose where the tokens go |
| **Protected contract** | call `settle` and `check` for its own outflows | use another contract's limit or escrow |

The guardian can only stop money, never move it. A stolen guardian key can
delay payments but cannot steal.

### Claim lifecycle

```
settle() over limit ──> Held ──(hold period ends)──> anyone: claim() ──> paid to recipient
                         │  └──(admin: release())──────────────────────> paid to recipient
                         └──(guardian/admin: freeze())──> Frozen
                                                           ├─(admin: refund())──> back to the protected contract
                                                           └─(admin: release())─> paid to recipient
```

### Contract interface

| Function | Who | What |
| --- | --- | --- |
| `settle(protocol, token, to, amount) -> Option<u64>` | protected contract | pay now or hold (hold mode) |
| `check(protocol, token, amount)` | protected contract | record or revert (check mode) |
| `claim(id)` | anyone | pay out a held claim after its hold period |
| `trip(caller, protocol, token, duration)` / `freeze(caller, id)` | guardian or admin | stop money |
| `release(id)` / `refund(id)` / `reset(protocol, token)` | admin | resolve |
| `set_limit` / `remove_limit` / `set_protected` / `set_guardian` / `propose_admin` / `accept_admin` | admin | configure |
| `status(protocol, token)`, `limit`, `get_claim`, `escrowed`, `admin`, `guardian`, `is_protected` | anyone | read |

Every state change emits an event (`OutflowSent`, `OutflowHeld`, `Tripped`,
`ClaimFrozen`, `ClaimPaid`, `ClaimRefunded`, ...), so an indexer or an
alerting bot can follow it.

## Security model and known limits

Read this before using Sluice for anything real.

- **Not audited.** Testnet only. This is hackathon code.
- **The admin is fully trusted.** The admin can raise or remove limits. Put
  the admin behind a multisig and, ideally, a timelock.
- **The hold period is the response window.** If nobody freezes an attacker's
  claim before its hold period ends, anyone can pay it out. Pick a hold period
  your team can cover (the demo uses 60 seconds only to keep it short).
- **Held funds leave the protected contract.** While the attacker's claims sit
  in escrow, the protected contract's balance is lower, so honest withdrawals
  can fail until the admin refunds the frozen claims (the demo shows this
  order).
- **The reference is the protected contract's own token balance.** Protocols
  that keep their funds in another contract (lent out, staked) need a
  different measure of liquidity. Not built yet.
- **Inflows raise the allowance within a window.** An attacker who deposits to
  raise the cap must then withdraw that deposit through the same limit, so
  this does not help a flash loan (the loan cannot be repaid while held).
- **Check mode cannot trip the breaker** by itself: a failed check reverts the
  whole transaction, including any trip. Use hold mode where possible, or let
  the guardian trip by hand.
- **Tokens with clawback** (some regulated assets): if the issuer claws back
  from the breaker, escrow accounting no longer matches the balance and new
  `settle` calls fail until the admin resolves it.
- The breaker does not use OpenZeppelin Stellar Contracts as a dependency:
  v0.8 targets soroban-sdk 28, which cannot be mixed with SDK 30. The roles
  are small and fully tested in this repo instead.

## What is mocked or unfinished

- **The demo vault is a test fixture** with a deliberately planted bug
  (`rescue`). It is not a real protocol and must not be reused.
- **The guardian is a plain key** in the demo. In production it would be a
  monitoring bot or a security team's multisig. No monitoring bot is included.
- **The dashboard is a read-only monitor.** It does not alert anyone, and
  the guardian and admin act through the CLI. A production deployment would
  pair it with a bot that watches the same events and freezes suspicious
  claims within the hold period.
- **The dashboard reads events from the testnet RPC**, which keeps about 7
  days of history. After that, the log and the claims table of an old run are
  empty while the gate and balances still show.
- **Not integrated with a live protocol** such as Blend; integrating one needs
  that protocol's team.

## Tests

`cargo test` runs 67 tests:

- `contracts/breaker/src/test/`: settle and check paths, rolling-window edges,
  floor allowance, fail-closed cases, authorization of every role (including
  "the guardian cannot release or refund"), claim lifecycle, events, and two
  proptest properties: the window cap is never exceeded, escrow always matches
  the breaker's balance, and no tokens are created or lost.
- `contracts/demo-vault/src/test.rs`: the full exploit scenario end to end
  against the real breaker contract, plus authorization checks.

## Repository layout

```
contracts/breaker/      the Sluice contract (lib.rs explains the design)
contracts/demo-vault/   demo-only vault with a planted bug
scripts/demo.sh         one-command testnet demo
dashboard/              live monitor page (plain HTML, CSS and JS; no build)
deployments/            recorded testnet deployment
AGENTS.md               guide for AI agents and contributors
```

## License

MIT. See [LICENSE](LICENSE).
