# AGENTS.md

Guide for AI coding agents (and humans in a hurry) working on Sluice. The
README explains what the project is for; this file says how to work on it.

## What this is

Sluice is an outflow circuit breaker for Soroban protocols: a Soroban contract
that rate-limits how fast a token can leave a protected contract and holds
anything over the limit in escrow for review.

| Path                     | What                                                       |
| ------------------------ | ---------------------------------------------------------- |
| `contracts/breaker/`     | The Sluice breaker contract (the product)                  |
| `contracts/demo-vault/`  | DEMO ONLY: a tiny vault with a deliberate bug (`rescue`)   |
| `scripts/demo.sh`        | One-command testnet demo: build, deploy, replay an exploit |
| `dashboard/`             | Live monitor page: plain HTML/CSS/JS, no build step        |
| `deployments/`           | Recorded testnet deployment (`testnet.json`)               |

## Commands

```bash
cargo test                                   # all tests (breaker + demo vault)
cargo test -p sluice-breaker                 # breaker only
stellar contract build --out-dir target/wasm # wasm for both contracts
./scripts/demo.sh                            # testnet demo (builds first)
./scripts/demo.sh --no-build                 # reuse target/wasm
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
- **Breaker invariants** that every change must keep (tests cover them):
  - The token balance of the breaker equals `escrowed(token)` after every call.
  - Within any rolling window, paid outflows never exceed the allowance.
  - The guardian can only stop money (trip, freeze), never move it.
  - Funds in a claim go only to the claim's recipient or back to the
    protected contract they came from.
  - Unknown callers and unconfigured tokens fail closed.
- Update state before calling out to a token (`pay_out` does this).
- Every state change emits an event (`src/events.rs`).
- New behavior needs a test in `contracts/breaker/src/test/`. Property tests
  live in `test/props.rs` (proptest).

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
