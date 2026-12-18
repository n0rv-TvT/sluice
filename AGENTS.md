# AGENTS.md

Guide for AI coding agents (and humans in a hurry) working on Sluice. The
README explains what the project is for; this file says how to work on it.

## What this is

Sluice is an outflow circuit breaker for Soroban protocols: a Soroban contract
that rate-limits how fast a token can leave a protected contract and holds
anything over the limit in escrow for review. Sluice Account applies the same
limit to a wallet: a smart account that gives an AI agent's key a spending
budget, with bigger payments co-signed by the owner or queued for the owner to
veto.

| Path                      | What                                                            |
| ------------------------- | --------------------------------------------------------------- |
| `contracts/breaker/`      | The Sluice breaker contract (the product)                       |
| `contracts/account/`      | Sluice Account: smart account with agent budgets (`__check_auth`) |
| `crates/window/`          | The rolling-window counter both contracts use (`no_std`)        |
| `tools/sign/`             | `sluice-sign`: signs the account's authorization entries (std)  |
| `contracts/demo-vault/`   | DEMO ONLY: a tiny vault with a deliberate bug (`rescue`)        |
| `contracts/demo-market/`  | DEMO ONLY: a thin constant-product market, the replay's oracle  |
| `contracts/demo-lending/` | DEMO ONLY: a lending pool that trusts that oracle (the replay)  |
| `scripts/demo.sh`         | One-command testnet demo: build, deploy, play out an exploit    |
| `scripts/replay.sh`       | The YieldBlox oracle drain on testnet, with and without Sluice  |
| `scripts/agent.sh`        | Sluice Account on testnet: an agent's budget, then a hijack     |
| `scripts/lib.sh`          | Helpers the scripts source (CLI wrappers, output, run record)   |
| `dashboard/`              | Live monitor page: plain HTML/CSS/JS, no build step             |
| `deployments/`            | Recorded testnet runs (demo, replay, `account-testnet.json`)    |

## Commands

```bash
cargo test                                   # all tests (breaker, account, demos, signer)
cargo test -p sluice-breaker                 # breaker only
cargo test -p sluice-account                 # account only (signs real auth entries)
cargo test -p sluice-demo-lending            # the replay, without testnet
stellar contract build --out-dir target/wasm # wasm for all contracts
./scripts/demo.sh                            # testnet demo (builds first)
./scripts/replay.sh                          # testnet replay of the YieldBlox drain
./scripts/agent.sh                           # Sluice Account on testnet
cargo build --release -p sluice-sign         # the signer agent.sh uses (it builds it too)
./scripts/demo.sh --no-build                 # reuse target/wasm (replay.sh too)
./scripts/demo.sh --watch                    # pause after deploy to open the dashboard
python3 -m http.server -d dashboard 8000     # serve the dashboard (or open the file)
```

Versions: Rust stable with the `wasm32v1-none` target (pinned in
`rust-toolchain.toml`), soroban-sdk `=30.0.0`, Stellar CLI 30.0.1.

## Rules

- **Testnet only.** Never point the demo or any script at mainnet.
- **Never commit keys.** The demo creates throwaway friendbot-funded keys in
  `.sluice-cli/` (gitignored). Do not move them, print secret keys, or add any
  `.env` with secrets.
- **The vault bug is deliberate.** `DemoVault::rescue` has no access check on
  purpose. Do not "fix" it; the demo depends on it. Never reuse the demo
  vault as a template for real code.
- **So is the pool's oracle.** `DemoLending` prices collateral at
  `ThinMarket::price`, the latest spot price, with no median or bounds: that
  is the YieldBlox misconfiguration the replay shows. Do not "fix" it, and
  never use either contract as a price source or lending template.
- **Breaker invariants** that every change must keep (tests cover them):
  - The token balance of the breaker equals `escrowed(token)` after every call.
  - Within any rolling window, paid outflows never exceed the allowance.
  - The guardian can only stop money (trip, freeze), never move it.
  - Funds in a claim go only to the claim's recipient or back to the
    protected contract they came from.
  - Unknown callers and unconfigured tokens fail closed.
- **Account invariants** (tests in `contracts/account/src/test/`):
  - An agent alone never spends more of a token than its budget within the
    window, counting every `transfer` the account authorizes, however deep in
    a call tree it is.
  - An agent alone can never call `approve`, `transfer_from`, `burn` or
    `burn_from`, change the account, cancel a payment or deploy a contract.
  - Anything the owner signs is allowed; owner and agent keys never overlap.
  - Queued payments are removed before they are paid.
- Update state before calling out to a token (`pay_out` and `execute` do).
- Every state change emits an event (`src/events.rs` in each contract).
- New behavior needs a test in the contract's `src/test/`. The breaker's
  property tests live in `test/props.rs` (proptest).

## Gotchas

- Tests create `Env` with `capture_snapshot_at_drop: false`. Snapshot files
  are slow to write and are not checked in; keep it that way.
- Contract functions panic with `Error` codes instead of returning `Result`,
  so `try_*` calls in tests return `soroban_sdk::Error`; compare with
  `Err(Ok(Error::X.into()))`.
- `settle` expects the tokens to be sent to the breaker *in the same
  transaction*, before the call. `check` mode moves no tokens.
- OpenZeppelin Stellar Contracts v0.8 depends on soroban-sdk 28, so it cannot
  be mixed into this SDK 30 workspace; roles are implemented in
  `contract.rs` / `storage.rs` instead.
- The dashboard is deliberately dependency-free: no npm, no bundler. It
  loads `@stellar/stellar-sdk` from jsDelivr with an SRI hash; if you bump
  the version, recompute the hash
  (`curl -s URL | openssl dgst -sha384 -binary | openssl base64 -A`). Keep
  it a classic script (not an ES module) so it still works from `file://`.
  Build DOM with `textContent`, never `innerHTML`: event data comes from chain.
- The SVG geometry in `dashboard/index.html` and the constants at the top of
  `dashboard/app.js` (`VESSEL_HEIGHT`, `GAUGE`, `GATE_TRAVEL`) must match.
- On Windows, build inside WSL. Keep files LF (`.gitattributes` enforces it);
  a CRLF `demo.sh` fails with `bash\r: No such file or directory`.
- The scripts stay compatible with macOS's bash 3.2: no `declare -n`,
  associative arrays or `${var,,}`. `lib.sh` uses `eval` for its one
  indirect array lookup (`ERR_TABLE`).
- Stellar CLI arguments of type `Option<...>` take JSON: pass an address as
  `--breaker '"C..."'`, and leave the flag out for `None`.
- The dashboard's `name` URL parameter only changes the page's wording
  ("the pool" instead of "the vault"); `vault` is still the parameter that
  holds the protected contract's ID.
- **Account budgets are fixed amounts, by necessity.** While a token is
  checking the account's authorization, `__check_auth` cannot call that same
  token (Soroban forbids re-entry), so the account cannot read its own
  balance there. A budget as a share of the balance is not possible this way.
- **The Stellar CLI cannot sign for a contract account.** `scripts/agent.sh`
  does it in steps: `contract invoke --build-only`, `tx simulate` (records
  the auth entries), `sluice-sign tx` (signs them), `tx simulate` again (now
  enforcing, so `__check_auth` runs and the fee covers it), `tx sign`, `tx
  send`. Signing keys reach `sluice-sign` through `SLUICE_SIGNING_KEYS`,
  never as arguments.
- When `__check_auth` refuses, the CLI only says `Error(Auth, InvalidAction)`.
  The account's own error code is in the diagnostic events, which `tx
  simulate -v` prints (`"error":{"contract":N}`); `agent.sh` reads it there.
- `lib.sh`'s `deploy` and `view` use `$ADMIN_KEY` (default `sluice-admin`);
  `agent.sh` sets it to `sluice-owner`.
- Account tests sign real authorization entries with `sluice_sign::sign_entry`
  and pass them to `env.set_auths`, so `__check_auth` runs as on the network.
  Use `env.try_invoke_contract_check_auth` to test one policy decision.
