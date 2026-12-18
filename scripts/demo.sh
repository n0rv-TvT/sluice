#!/usr/bin/env bash
# Sluice demo on Stellar testnet.
#
# Deploys a fresh breaker and a deliberately vulnerable demo vault, then plays
# out an exploit: the attacker gets one small slice, the rest is held, frozen
# and sent back, and an honest user still gets paid.
#
# Usage:   ./scripts/demo.sh [--no-build] [--watch]
#            --no-build  reuse the wasm in target/wasm
#            --watch     wait after deploying, so you can open the live
#                        dashboard (dashboard/index.html) before the exploit
# Needs:   stellar CLI 30.x; Rust with the wasm32v1-none target (unless --no-build)
# Network: testnet only. Throwaway keys are created in ./.sluice-cli (gitignored)
#          and funded by friendbot. Takes about 3 to 4 minutes.

set -euo pipefail

# shellcheck source=scripts/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"
OUT_JSON="$ROOT/deployments/last-run.json"

BUILD=1
WATCH=0
for arg in "$@"; do
  case "$arg" in
    --no-build) BUILD=0 ;;
    --watch) WATCH=1 ;;
    -h | --help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

status() { breaker_status "$BREAKER" "$VAULT" "$XLM" vault; }

# ------------------------------------------------------------------ prerequisites

require_cli

printf '%sSluice: an outflow circuit breaker for Soroban, live on Stellar testnet%s\n' "$B" "$RST"
say "A demo vault holds 1 500 XLM. Its rescue() function has a planted bug: anyone can call it"
say "and take everything. The vault pays every outflow through Sluice, limited to 10 % of its"
say "liquidity per hour. Watch what the attacker actually gets."

section "Build the contracts"
build_contracts "$BUILD" sluice_breaker sluice_demo_vault

section "Create fresh throwaway testnet accounts (friendbot)"
# New keys on every run, so every run starts from 10 000 XLM per account.
fresh_keys admin guardian alice bob attacker loot
ADMIN="$(key admin)"
GUARDIAN="$(key guardian)"
ALICE="$(key alice)"
BOB="$(key bob)"
ATTACKER="$(key attacker)"
LOOT="$(key loot)"
XLM="$(st contract id asset --asset native --network "$NET" 2>/dev/null)"
say "admin $ADMIN  (protocol governance)"
say "guardian $GUARDIAN  (security on-call: can only stop money)"
say "attacker $ATTACKER, sending loot to $LOOT"

section "Deploy the breaker and the demo vault"
deploy breaker sluice_breaker -- --admin "$ADMIN" --guardian "$GUARDIAN"
BREAKER="$DEPLOYED"
ok "breaker  $BREAKER"
deploy vault sluice_demo_vault -- --token "$XLM" --breaker "$BREAKER"
VAULT="$DEPLOYED"
ok "vault    $VAULT"

# The live dashboard for this run.
dashboard_link "$BREAKER" "$VAULT" "$XLM"
say "Watch it live in a browser:"
say "$DASHBOARD"
if [ "$WATCH" -eq 1 ]; then
  read -r -p "   Press Enter when the dashboard is open... " _
fi

section "Admin protects the vault: 10 % of liquidity per hour, floor 50 XLM, hold ${HOLD}s, cooldown 1 h"
send "protect vault" sluice-admin "$BREAKER" -- set_protected --protocol "$VAULT" --enabled true
LIMIT="{\"max_bps\":1000,\"min_allowance\":\"$(xlm 50)\",\"window\":3600,\"hold_period\":$HOLD,\"cooldown\":3600}"
send "set limit" sluice-admin "$BREAKER" -- set_limit --protocol "$VAULT" --token "$XLM" --limit "$LIMIT"

section "Alice deposits 1 000 XLM and Bob 500 XLM"
send "alice deposits" sluice-alice "$VAULT" -- deposit --from "$ALICE" --amount "$(xlm 1000)"
send "bob deposits" sluice-bob "$VAULT" -- deposit --from "$BOB" --amount "$(xlm 500)"
status

section "Alice withdraws 100 XLM (normal use)"
send "alice withdraws 100" sluice-alice "$VAULT" -- withdraw --owner "$ALICE" --to "$ALICE" --amount "$(xlm 100)"
held_or_paid
status

LOOT_BEFORE="$(balance "$LOOT")"
section "The attacker finds the rescue() bug and drains the vault in steps"
say "Step 1: take 40 XLM"
send "attacker rescue 40" sluice-attacker "$VAULT" -- rescue --to "$LOOT" --amount "$(xlm 40)"
held_or_paid
say "Step 2: take 500 XLM"
send "attacker rescue 500" sluice-attacker "$VAULT" -- rescue --to "$LOOT" --amount "$(xlm 500)"
held_or_paid; CLAIM_A="$RESULT"
say "Step 3: take the remaining 860 XLM"
send "attacker rescue 860" sluice-attacker "$VAULT" -- rescue --to "$LOOT" --amount "$(xlm 860)"
held_or_paid; CLAIM_B="$RESULT"
status
[ "$CLAIM_A" != "null" ] && [ "$CLAIM_B" != "null" ] || die "expected steps 2 and 3 to be held"

section "The guardian (on-call key) freezes the attacker's claims"
send "guardian freezes A" sluice-guardian "$BREAKER" -- freeze --caller "$GUARDIAN" --id "$CLAIM_A"
send "guardian freezes B" sluice-guardian "$BREAKER" -- freeze --caller "$GUARDIAN" --id "$CLAIM_B"

section "What the guardian and the attacker cannot do"
say "The guardian tries to move the frozen funds itself:"
expect_fail "guardian refund" sluice-guardian "$BREAKER" -- refund --id "$CLAIM_A"
say "The attacker tries to collect a frozen claim:"
expect_fail "attacker claim" sluice-attacker "$BREAKER" -- claim --id "$CLAIM_A"

section "The admin sends the frozen funds back to the vault"
send "admin refunds A" sluice-admin "$BREAKER" -- refund --id "$CLAIM_A"
send "admin refunds B" sluice-admin "$BREAKER" -- refund --id "$CLAIM_B"
status

section "Bob withdraws 50 XLM while the breaker is still tripped"
send "bob withdraws 50" sluice-bob "$VAULT" -- withdraw --owner "$BOB" --to "$BOB" --amount "$(xlm 50)"
held_or_paid; CLAIM_C="$RESULT"
if [ "$CLAIM_C" != "null" ]; then
  say "Bob's claim is not frozen, so after the ${HOLD}s hold period anyone can pay it out."
  say "Too early now:"
  expect_fail "early claim" sluice-alice "$BREAKER" -- claim --id "$CLAIM_C"
  say "Waiting $((HOLD + 10))s for the hold period (plus a few ledgers) ..."
  sleep $((HOLD + 10))
  BOB_BEFORE="$(balance "$BOB")"
  send "alice pays out bob's claim" sluice-alice "$BREAKER" -- claim --id "$CLAIM_C"
  ok "Bob received $(fmt_xlm $(($(balance "$BOB") - BOB_BEFORE))) (Alice paid the fee; anyone can)"
fi
status

LOOT_GAIN=$(($(balance "$LOOT") - LOOT_BEFORE))
section "Result"
say "The attacker tried to take 1 400 XLM and got ${B}$(fmt_xlm "$LOOT_GAIN")${RST}."
say "Without Sluice, the same bug would have emptied the vault in one call."
say ""
say "breaker  $BREAKER"
say "vault    $VAULT"
say "token    $XLM (native XLM)"
say "${DIM}$EXPLORER/contract/$BREAKER${RST}"
say "Dashboard: $DASHBOARD"

write_run_json "$OUT_JSON" "\"breaker\": \"$BREAKER\",
  \"vault\": \"$VAULT\",
  \"token\": \"$XLM\",
  \"attacker_gain_stroops\": $LOOT_GAIN"
say "Contract IDs and all ${#TXS[@]} transaction hashes: deployments/last-run.json"
