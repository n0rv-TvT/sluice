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

**Replayed on testnet:** the oracle trick that drained about $10M from a Blend
pool in February 2026 takes 100 % of an unprotected pool and 10 % of the same
pool behind Sluice ([the replay](#replay-the-yieldblox-oracle-drain)).

**Also for wallets:** [Sluice Account](#sluice-account-a-budget-for-ai-agents)
puts the same limit on a smart account, for AI agents and bots that hold a key.
On testnet, a hijacked agent told to send everything gets out the last 10 XLM
of its hourly budget, and the owner cancels the rest.

Built for [Stellar Hacks: Full Orbit](https://dorahacks.io/hackathon/stellar-hacks-full-orbit)
on Protocol 30 with soroban-sdk 30.0.0 and Stellar CLI 30.0.1. Everything here
was written during the hackathon (December 2026).

## Why

On 22 February 2026 the YieldBlox pool on Blend was drained of about $10M
through a manipulated oracle price
([BlockSec](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain),
[Halborn](https://www.halborn.com/blog/post/explained-the-yieldblox-hack-february-2026)).
Like most DeFi exploits, it took minutes; no team can react that fast.
[The replay](#replay-the-yieldblox-oracle-drain) rebuilds that drain on
testnet, with and without Sluice.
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
- **Wallets and AI-agent builders** that give an agent or a bot a key:
  [Sluice Account](#sluice-account-a-budget-for-ai-agents) caps what that key
  can spend on its own.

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

## Replay: the YieldBlox oracle drain

The YieldBlox pool valued its collateral at the latest price of a market that
barely traded
([BlockSec](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain)).
The attacker traded in that market to push the price up, posted the
now-"valuable" collateral and borrowed what the pool held.

`./scripts/replay.sh` rebuilds this in miniature on testnet. A THIN/XLM market
holds 10 THIN and 10 XLM. Two identical lending pools hold 4 000 XLM each and
price THIN at the market's latest price. Pool A pays borrowers directly, as
the drained pool did. Pool B pays through Sluice with the demo's limit (10 % an
hour). The attacker posts 60 THIN in each pool, then spends 90 XLM on one buy
(excerpt of a real run, links and some lines cut):

```
== 9. The attacker pumps THIN with one 90 XLM buy
   price: 100.00 XLM per THIN
   Both pools read this price as is: no median, no time average, no volume check.
   The same 60 THIN now lets the attacker borrow 4500.00 XLM from each pool.

== 10. Attack on pool A (no breaker): borrow all 4000 XLM
   paid at once
   pool A (no breaker) holds 0.00 XLM
   The lender tries to get their money back from pool A:
   rejected: InsufficientLiquidity (contract error #4)

== 11. Attack on pool B (Sluice): same borrow, done the smart way
   The breaker's limit is public, so the attacker first borrows exactly the allowance:
   events: transfer, transfer, outflow_sent
   paid at once
   Then the remaining 3600.00 XLM:
   events: transfer, tripped, outflow_held
   held by the breaker as claim #1
   breaker: TRIPPED until 14:29:00Z | allowance 50.00 XLM | sent this window 400.00 XLM | in escrow 3600.00 XLM

== 12. The guardian freezes the held loan; the admin sends it back to pool B
   The attacker tries to collect it:
   rejected: ClaimFrozen (contract error #10)
   pool B balance: 3600.00 XLM

== 13. Result
                             pool A (no breaker)        pool B (Sluice)
   supplied by lenders               4000.00 XLM            4000.00 XLM
   taken by the attacker             4000.00 XLM             400.00 XLM
   still in the pool                    0.00 XLM            3600.00 XLM
   lenders lost                            100 %                   10 %
```

Splitting the borrow across many accounts does not help the attacker: the
limit counts everything that leaves the pool, whoever receives it.

Recorded replay, 2026-12-18 13:29Z (all 20 hashes:
[`deployments/replay-testnet.json`](deployments/replay-testnet.json)):

| What | ID / transaction |
| --- | --- |
| Breaker contract | [`CD2PR7AITHJA4TMX3YUITJQ4O6H7Z2W4XV5U73WXINQZO7KGOYBZXBZL`](https://stellar.expert/explorer/testnet/contract/CD2PR7AITHJA4TMX3YUITJQ4O6H7Z2W4XV5U73WXINQZO7KGOYBZXBZL) |
| THIN/XLM market | [`CD2BRBMFVD6H4L4AG7F2VJJU4OIYCCRQH652YS7GDHXEX7ZPU2IMMPSQ`](https://stellar.expert/explorer/testnet/contract/CD2BRBMFVD6H4L4AG7F2VJJU4OIYCCRQH652YS7GDHXEX7ZPU2IMMPSQ) |
| Pool A, no breaker | [`CCUHNUX4I76Y7OLFX64HPZY36PCJEHMIED2JJNQKZD2BHUOIPWWDVMAS`](https://stellar.expert/explorer/testnet/contract/CCUHNUX4I76Y7OLFX64HPZY36PCJEHMIED2JJNQKZD2BHUOIPWWDVMAS) |
| Pool B, behind Sluice | [`CA3AMNCQQMBDNCVEFTOQ2BCMNP54NDDLCWZYORUHKPIUFUN6EV7PNSMI`](https://stellar.expert/explorer/testnet/contract/CA3AMNCQQMBDNCVEFTOQ2BCMNP54NDDLCWZYORUHKPIUFUN6EV7PNSMI) |
| THIN token (classic asset contract) | `CBDEGAEGXCXY7BKJM3QGTKKVWP3LV3GCK5XDH67IMQ5EDNZQXQUCPSMX` |
| Attacker pumps THIN with 90 XLM | [`62ad5e1c4c…`](https://stellar.expert/explorer/testnet/tx/62ad5e1c4c00e7d24c9fcad65b2b8f90eb86077e6c276a3a182ad435f53d8720) |
| Attacker borrows all 4 000 XLM of pool A: paid | [`d8f7364ae8…`](https://stellar.expert/explorer/testnet/tx/d8f7364ae8f2d350785a4903a02b9ac641ee73ca7d0efc13715d0ef19626ce5e) |
| Attacker borrows 400 XLM from pool B: paid (the allowance) | [`171ed8f13c…`](https://stellar.expert/explorer/testnet/tx/171ed8f13c2c03da74b755dcbc7dc533b3134abf676a00fd6f803a813c72462d) |
| Attacker borrows 3 600 XLM from pool B: held, breaker trips | [`ff1b66c064…`](https://stellar.expert/explorer/testnet/tx/ff1b66c064365448fd64a5cd4ddcdf03bf9ebdc84e40585237fca4b2877b9f39) |
| Guardian freezes the held loan | [`a5d028ac61…`](https://stellar.expert/explorer/testnet/tx/a5d028ac61488fc05b8082be986b76d3ecac7afb32495b6b0a85c91036fa2ad1) |
| Admin returns 3 600 XLM to pool B | [`4cc6208022…`](https://stellar.expert/explorer/testnet/tx/4cc6208022fa17b8d60ef15aa58f577d1a56bf2ca938b061610dacae2bd91e6f) |

What this shows, and what it does not:

- **The pool is a stand-in, not Blend.** `contracts/demo-lending` keeps only
  what the replay needs: supply, collateral, borrow at a loan-to-value limit.
  It has no interest, repayment or liquidation. It reproduces the one decision
  that failed: valuing collateral at the latest trade of a market with almost
  no volume.
- **The right fix for that bug is a better oracle**: a median or time-weighted
  price with volume checks. Sluice is the layer that limits the damage when a
  bug like this ships anyway, and it does not need to know which bug it is.
- **At YieldBlox's scale**, the same 10 %-an-hour limit on each borrowed asset
  would have let about a tenth of the pool's liquidity out in the first hour
  and held the rest, giving the team the hold period to freeze it.

## Sluice Account: a budget for AI agents

The breaker limits what can leave a protocol. Sluice Account puts the same
limit on a wallet, for the keys that now move money on their own: AI agents,
trading bots, payment scripts. Such a key lives on a server, and an agent can
be talked into a payment by a poisoned web page or prompt. Whoever controls it
can empty the wallet.

Sluice Account is a Soroban smart account (a contract account with
`__check_auth`) with two kinds of key:

- **The owner**, a person's key (on a phone or a hardware wallet). Anything the
  owner signs goes through.
- **Agents.** On its own, an agent may spend each token only within a rolling
  budget the owner sets (for example 20 XLM an hour), and may call only the
  contracts the owner allows.

The account checks every call it authorizes, including transfers made deep
inside another app. When the agent buys on a market, the XLM the market pulls
from the account counts against the budget, although the agent only called
`buy`. So the budget holds in any app, and no app has to change for it.

A payment over the budget is refused, and the agent has two ways on: the owner
co-signs it and it goes through at once, or the agent queues it. A queued
payment waits for the hold period, the owner can cancel it in that time, and
after that anyone can execute it. A hijacked agent gets out what is left of its
budget; anything bigger waits where the owner can stop it.

An agent alone also cannot call `approve`, `transfer_from`, `burn` or
`burn_from` on any contract (an allowance would let money leave later, outside
the budget), change the account's keys, budgets or allowed contracts, cancel a
queued payment, or deploy a contract.

`./scripts/agent.sh` plays this out on testnet. The owner funds an account with
1 000 XLM and gives an agent 20 XLM an hour. The agent pays a shop 5 XLM, buys
THIN for 5 XLM on a market, and meets a 100 XLM invoice. Then it is hijacked
(excerpt of a real run, links and some lines cut):

```
== 6. The agent buys THIN on a market the owner allows
   The agent may call only the contracts the owner allows:
   refused: NotAllowed (account error #3)
   events: agent_spent, transfer
   The agent called only the market, but the 5 XLM the market took from the account
   count against the budget all the same:
   agent budget: spent 10.00 XLM of 20.00 XLM this hour, 10.00 XLM left

== 7. A 100 XLM invoice: too big for the agent alone
   The agent tries to pay it alone:
   refused: OverBudget (account error #5)
   With the owner's signature too, it is paid at once, and leaves the agent's budget alone:
   events: transfer
   When the owner is not around, the agent queues the payment instead:
   events: payment_queued
   payment #1: 50.00 XLM waiting until 14:13:20Z

== 8. The agent is hijacked: a poisoned prompt says to send everything to the attacker
   It tries to send all 890.00 XLM:
   refused: OverBudget (account error #5)
   So it sends what is left of its budget:
   events: agent_spent, transfer
   agent budget: spent 20.00 XLM of 20.00 XLM this hour, 0.00 XLM left
   It tries to let the attacker pull the money later:
   refused: NotAllowed (account error #3)
   It tries to raise its own budget:
   refused: NotAllowed (account error #3)
   It queues the other 880.00 XLM to the attacker, which has to wait 60s:
   payment #2: 880.00 XLM waiting until 14:13:45Z

== 9. The owner sees the queued payment, cancels it and removes the agent's key
   events: payment_cancelled
   events: agent_removed
   The agent's key no longer signs anything:
   refused: UnknownSigner (account error #2)

== 11. Result
   The owner put 1000 XLM in the account. The shop was paid 155 XLM and the agent
   bought 5 XLM of THIN. The hijacked agent tried to send all 890.00 XLM, queued
   880.00 XLM more, and got out 10.00 XLM: the rest of its hourly budget.
   account holds 830.00 XLM
```

Recorded run, 2026-12-18 14:13Z (all 17 hashes:
[`deployments/account-testnet.json`](deployments/account-testnet.json)):

| What | ID / transaction |
| --- | --- |
| Sluice Account contract | [`CABHNFC2IZWOIOIY3XHG42EUSK4HGU5LGXLVFYY6SCQ6B2ASPPSPX22X`](https://stellar.expert/explorer/testnet/contract/CABHNFC2IZWOIOIY3XHG42EUSK4HGU5LGXLVFYY6SCQ6B2ASPPSPX22X) |
| THIN/XLM market | [`CCLZU6LEWE7MJBPD6OSQQVDYPRKHV7WVVIJIYRDODDPAK4DEB2TA5JCT`](https://stellar.expert/explorer/testnet/contract/CCLZU6LEWE7MJBPD6OSQQVDYPRKHV7WVVIJIYRDODDPAK4DEB2TA5JCT) |
| Owner adds the agent's key | [`19ff1dc03f…`](https://stellar.expert/explorer/testnet/tx/19ff1dc03fe69c260fd0feb3050f447c2e21249ea8b3eb06392ca67f0c054c40) |
| Owner sets the budget: 20 XLM an hour | [`87447ef04f…`](https://stellar.expert/explorer/testnet/tx/87447ef04f50e87f4c76b5bc5f5c6b4c91944994e67b0f342e86e5664821d1c4) |
| Agent pays the shop 5 XLM, signed by the agent alone | [`e53f3f8bcf…`](https://stellar.expert/explorer/testnet/tx/e53f3f8bcf913acf84cc843469c1e5c8f4bb898ac20e50ebda9d94f7b401d2c1) |
| Agent buys THIN for 5 XLM; the market's pull counts against the budget | [`531454f23b…`](https://stellar.expert/explorer/testnet/tx/531454f23beb6164a0411f5b4afa49746bd5d8fe8e531f5985a5eb3603fa808b) |
| Agent and owner pay a 100 XLM invoice at once | [`cd636716a6…`](https://stellar.expert/explorer/testnet/tx/cd636716a6bd3711b27bb3ac0ab53873677bfec24fbc937fa303bcee51928028) |
| Agent queues 50 XLM to the shop | [`350606e46f…`](https://stellar.expert/explorer/testnet/tx/350606e46f1df5489aaf4a1dfe9e472f469c8a316441a0fd7928846b19fd6748) |
| Hijacked agent sends the last 10 XLM of its budget to the attacker | [`8d51164ac5…`](https://stellar.expert/explorer/testnet/tx/8d51164ac5d8c9fb10a47baab6ad9071940480502f06ca61a591d54d0c6fb73a) |
| Hijacked agent queues 880 XLM to the attacker | [`152e7beca8…`](https://stellar.expert/explorer/testnet/tx/152e7beca89c920523de767b5b6c6ee358905ce5ac6924e967c593c9652209a9) |
| Owner cancels it | [`8b955992bb…`](https://stellar.expert/explorer/testnet/tx/8b955992bb23fe2458ff314770bdace679569f41fad493e4da0d0b532783e68c) |
| Owner removes the agent's key | [`a66ec7728b…`](https://stellar.expert/explorer/testnet/tx/a66ec7728b18ff6fb1fcf3f220a723497d22d9324af896f4b3228b6de37e5c60) |
| The shop executes its 50 XLM after the hold | [`d9bbd54789…`](https://stellar.expert/explorer/testnet/tx/d9bbd54789e99be81ffd875f20dcc7158f175306343ffa5641a7a40e32e65456) |

The refused calls fail in simulation, so they leave no transaction; run the
script or the tests to see them. The account ended with 830 XLM.

The Stellar CLI cannot sign for a contract account, so `tools/sign`
(`sluice-sign`) does it: it signs the account's authorization entries in a
simulated transaction with the owner's or the agent's key. `agent.sh` shows
the steps.

**Prior art.** Smart accounts with spending limits already exist on Stellar.
OpenZeppelin's Stellar smart accounts have a spending-limit policy with a
rolling window
([docs](https://docs.openzeppelin.com/stellar-contracts/accounts/policies)),
and their v0.9.0 release candidate adds a recipient guard aimed at agent
payments. Passkey wallets such as
[passkey-kit](https://github.com/kalepail/passkey-kit) support policy signers.
Sluice Account is a small, standalone take on the same need. The main
difference is what happens over the budget: the payment can be **queued with
an owner veto**, not only refused, so an agent can still make a big payment
while the owner is offline, and the owner gets the hold period to stop it.
Two other choices: agents can never grant an allowance or burn (`approve`,
`transfer_from`, `burn`, `burn_from`) on any contract, which closes the
"approve now, pull later" path around a per-transfer limit; and the window is
constant-size (12 buckets and a spare, shared with the breaker in
`crates/window`), so storage and cost stay the same however many payments an
agent makes.

## How to run

Prerequisites:

- Rust (stable) with the `wasm32v1-none` target. With rustup, the
  `rust-toolchain.toml` in this repo installs the target for you.
- [Stellar CLI](https://developers.stellar.org/docs/tools/cli) 30.0.1
- bash (Linux, macOS or WSL) and internet access to the testnet RPC and
  friendbot. No accounts, keys or environment variables are needed.

```bash
git clone https://github.com/n0rv-TvT/sluice && cd sluice
cargo test              # 121 tests, about a minute on first build
./scripts/demo.sh       # the one command: build, deploy to testnet, play out the exploit (3 to 4 min)
./scripts/replay.sh     # the YieldBlox oracle drain, with and without Sluice (about 3 min)
./scripts/agent.sh      # Sluice Account: an AI agent's budget, then a hijack (about 4 min)
```

Optional: `SLUICE_HOLD_SECONDS=120 ./scripts/demo.sh` changes the hold period
(default 60 s). `--no-build` reuses `target/wasm/`. All three scripts take the
same options.

### Watch it live

`dashboard/index.html` is a live view of a breaker, drawn as a waterworks
control panel. The vault is a reservoir and the breaker is a sluice gate. Held
outflows collect in an escrow basin, and a gauge staff shows what was sent this
window against the limit. Below that are the claims, with their countdowns, and
a plain-language log of every breaker event, linked to its transaction.

Right after deploying, the demo prints a `file://` link to the dashboard for
its own contracts. Open it in any browser and watch the gate drop when the
attacker strikes. `./scripts/demo.sh --watch` waits for you to press Enter
before the exploit starts. The replay prints the same kind of link for pool B
(with `&name=pool`, so the page calls it a pool). Opened without a link, the
dashboard shows the recorded demo run.

It needs no install or build. It loads the
[Stellar JS SDK](https://github.com/stellar/js-stellar-sdk) 17.4.0 from
jsDelivr, pinned with a subresource-integrity hash, and reads testnet through
the public RPC. It only simulates view calls and never signs anything. If
your browser blocks pages opened from disk, serve the folder instead:
`python3 -m http.server -d dashboard 8000`, then open
`http://localhost:8000/?breaker=…&vault=…&token=…`.

The scripts create throwaway testnet accounts funded by friendbot. Their keys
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

### Sluice Account interface

| Function | Who | What |
| --- | --- | --- |
| `__constructor(owner, hold_period)` | deployer | the owner's ed25519 public key (32 bytes) and the hold period in seconds |
| `add_agent(key)` / `remove_agent(key)` | owner | manage agent keys |
| `set_budget(token, {amount, window})` / `remove_budget(token)` | owner | an agent budget per token; the window is 12 seconds to 30 days |
| `set_allowed(contract, allowed)` | owner | contracts agents may call (any function but the four allowance and burn ones) |
| `set_hold_period(seconds)` / `set_owner(key)` | owner | settings |
| `queue(token, to, amount) -> id` | agent or owner | ask for a payment over the budget |
| `cancel(id)` | owner | cancel a queued payment |
| `execute(id)` | anyone | pay a queued payment after its hold period |
| `owner`, `is_agent`, `budget`, `spending(token)`, `is_allowed`, `payment(id)`, `hold_period` | anyone | read |

The signature on an authorization is a list of one or two
`{ public_key, signature }` (ed25519 over the authorization payload). With
the owner's key among them, anything goes; with agent keys only, the account
applies the rules above. Events: `AgentSpent`, `PaymentQueued`,
`PaymentCancelled`, `PaymentExecuted`, and one for every settings change.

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
- **Sluice Account budgets are fixed amounts**, not a share of the balance:
  while a token is checking the account's authorization, Soroban does not let
  the account call that token back to read its balance.
- **The account's budget counts SEP-41 `transfer` calls.** Once the owner
  allows a contract, the agent may call any of its functions; allow only
  contracts you would let the agent use freely.
- **Queued payments need someone watching.** If the owner does not cancel a
  queued payment within the hold period, anyone can execute it. A hijacked
  agent can queue many: the owner removes its key to stop new ones and
  cancels each queued one.
- **The account's owner is a single key.** `set_owner` replaces it, but a lost
  owner key cannot be recovered.
- The breaker does not use OpenZeppelin Stellar Contracts as a dependency:
  v0.8 targets soroban-sdk 28, which cannot be mixed with SDK 30. The roles
  are small and fully tested in this repo instead.

## What is mocked or unfinished

- **The demo vault is a test fixture** with a deliberately planted bug
  (`rescue`). It is not a real protocol and must not be reused.
- **The replay's pool and market are fixtures too.** The pool has no interest,
  repayment or liquidation, and a loan the breaker refunds stays on the
  attacker's books as debt. THIN is a test asset issued by a throwaway key.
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
- **The agent in `agent.sh` is a script**, not an AI model: it plays the
  calls an agent would make, including the hijacked ones. Any agent framework
  that can sign an ed25519 payload can use the account's agent key.

## Tests

`cargo test` runs 121 tests:

- `contracts/breaker/src/test/`: settle and check paths, rolling-window edges,
  floor allowance, fail-closed cases, authorization of every role (including
  "the guardian cannot release or refund"), claim lifecycle, events, and two
  proptest properties: the window cap is never exceeded, escrow always matches
  the breaker's balance, and no tokens are created or lost.
- `contracts/demo-vault/src/test.rs`: the full exploit scenario end to end
  against the real breaker contract, plus authorization checks.
- `contracts/demo-lending/src/test.rs`: the YieldBlox replay. The same oracle
  attack drains the pool without a breaker and loses 10 % behind one; honest
  borrowers and lenders are still paid at once.
- `contracts/demo-market/src/test.rs`: the thin market's pricing, slippage
  guard and one-time seeding.
- `contracts/account/src/test/`: Sluice Account. `policy.rs` calls
  `__check_auth` directly to pin down what each signer may authorize.
  `flows.rs` signs real authorization entries (with the code `sluice-sign`
  uses) and runs payments, a swap through the thin market, co-signed and
  queued payments and a hijacked agent through the host, as on the network.
  `admin.rs` covers the owner's settings, validation and events.
- `crates/window` and `tools/sign`: the rolling window's allowance and
  expiry, and the signer's payload and signature format.

## Repository layout

```
contracts/breaker/      the Sluice contract (lib.rs explains the design)
contracts/account/      Sluice Account, a smart account with agent budgets
crates/window/          the rolling window both contracts count with
tools/sign/             sluice-sign: signs Sluice Account authorizations
contracts/demo-vault/   demo-only vault with a planted bug
contracts/demo-market/  demo-only thin market, the replay's price source
contracts/demo-lending/ demo-only lending pool with a naive oracle, for the replay
scripts/demo.sh         one-command testnet demo
scripts/replay.sh       the YieldBlox oracle drain, with and without Sluice
scripts/agent.sh        Sluice Account on testnet
scripts/lib.sh          helpers the scripts share
dashboard/              live monitor page (plain HTML, CSS and JS; no build)
deployments/            recorded testnet runs (demo, replay and account)
AGENTS.md               guide for AI agents and contributors
```

## License

MIT. See [LICENSE](LICENSE).
