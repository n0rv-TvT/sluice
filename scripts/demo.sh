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

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CFG="$ROOT/.sluice-cli"
NET="testnet"
WASM_DIR="$ROOT/target/wasm"
OUT_JSON="$ROOT/deployments/last-run.json"
HOLD="${SLUICE_HOLD_SECONDS:-60}"
EXPLORER="https://stellar.expert/explorer/testnet"
STROOPS=10000000 # 1 XLM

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

# ------------------------------------------------------------------ output helpers

if [ -t 1 ]; then
  B=$'\e[1m'; DIM=$'\e[2m'; GRN=$'\e[32m'; YLW=$'\e[33m'; RED=$'\e[31m'; CYN=$'\e[36m'; RST=$'\e[0m'
else
  B=""; DIM=""; GRN=""; YLW=""; RED=""; CYN=""; RST=""
fi

step=0
section() { step=$((step + 1)); printf '\n%s%s== %d. %s%s\n' "$B" "$CYN" "$step" "$1" "$RST"; }
say() { printf '   %s\n' "$*"; }
ok() { printf '   %s%s%s\n' "$GRN" "$*" "$RST"; }
warn() { printf '   %s%s%s\n' "$YLW" "$*" "$RST"; }
die() { printf '%serror:%s %s\n' "$RED" "$RST" "$*" >&2; exit 1; }

xlm() { echo $(($1 * STROOPS)); }
fmt_xlm() { awk -v s="$1" 'BEGIN { printf "%.2f XLM", s / 1e7 }'; }
fmt_time() { date -u -d "@$1" +%H:%M:%SZ 2>/dev/null || date -u -r "$1" +%H:%M:%SZ; }
json_field() { printf '%s' "$1" | sed -E "s/.*\"$2\":\"?(-?[0-9]+)\"?.*/\1/"; }

ERRORS=(_ NotProtected NotConfigured InvalidAmount InvalidLimit NotReceived RateLimited Tripped
  ClaimNotFound ClaimNotReady ClaimFrozen AlreadyFrozen Unauthorized NoPendingAdmin
  InvalidRecipient InvalidDuration Overflow)

st() { stellar --config-dir "$CFG" "$@"; }

# Hash of the last transaction the CLI signed, from its log.
tx_hash() { sed -nE 's/.*Signing transaction: ([0-9a-f]{64}).*/\1/p' "$1" | tail -1; }

# Names of the events in the CLI's log. Decoded events read
# "Event: ClaimFrozen (claim_frozen), ..."; events of other contracts called
# along the way read "Event: [{"symbol":"outflow_held"}, ...]".
event_names() {
  sed -nE 's/.*Event: [A-Za-z]+ \(([a-z_]+)\).*/\1/p; s/.*Event: \[\{"symbol":"([a-z_]+)".*/\1/p' "$1" |
    paste -sd, - | sed 's/,/, /g'
}

TXS=() # "label|hash"

# Sends a contract call. Prints the result, the events it emitted and a link.
# Usage: send <label> <source key> <contract id> -- <fn> [args...]
# The call's return value is left in $RESULT.
send() {
  local label="$1" source="$2" id="$3"; shift 4
  local err; err="$(mktemp)"
  if ! RESULT="$(st contract invoke --id "$id" --source "$source" --network "$NET" -- "$@" 2>"$err")"; then
    cat "$err" >&2; rm -f "$err"; die "$label failed"
  fi
  local hash; hash="$(tx_hash "$err")"
  local events; events="$(event_names "$err")"
  rm -f "$err"
  TXS+=("$label|$hash")
  [ -n "$events" ] && say "${DIM}events: $events${RST}"
  say "${DIM}tx: $EXPLORER/tx/$hash${RST}"
}

# A call that must fail. Prints the reason. Nothing is sent: the CLI stops at
# simulation, so a failed call leaves no transaction behind.
# Usage: expect_fail <label> <source key> <contract id> -- <fn> [args...]
expect_fail() {
  local label="$1" source="$2" id="$3"; shift 4
  local out
  if out="$(st contract invoke --id "$id" --source "$source" --network "$NET" -- "$@" 2>&1)"; then
    die "$label unexpectedly succeeded"
  fi
  local code; code="$(printf '%s' "$out" | grep -oE 'Error\(Contract, #[0-9]+\)' | head -1 | grep -oE '[0-9]+' || true)"
  if [ -n "$code" ]; then
    ok "rejected: ${ERRORS[$code]} (contract error #$code)"
  elif printf '%s' "$out" | grep -qE 'Error\(Auth|Missing signing key'; then
    ok "rejected: the contract requires the admin's signature, which this key cannot give"
  else
    ok "rejected: $(printf '%s' "$out" | grep -m1 -i error)"
  fi
}

view() { # read-only call, prints JSON
  local id="$1"; shift 2
  st contract invoke --id "$id" --source sluice-admin --network "$NET" --send=no -- "$@" 2>/dev/null
}

balance() { view "$XLM" -- balance --id "$1" | tr -d '"'; }

status() {
  local s; s="$(view "$BREAKER" -- status --protocol "$VAULT" --token "$XLM")"
  local until; until="$(json_field "$s" tripped_until)"
  local state="${GRN}open${RST}"
  [ "$until" != "0" ] && state="${RED}TRIPPED until $(fmt_time "$until")${RST}"
  say "breaker: $state | allowance $(fmt_xlm "$(json_field "$s" allowance)") | sent this window $(fmt_xlm "$(json_field "$s" used)") | in escrow $(fmt_xlm "$(json_field "$s" escrowed)")"
  say "vault balance: $(fmt_xlm "$(balance "$VAULT")")"
}

held_or_paid() {
  if [ "$RESULT" = "null" ]; then ok "paid at once"; else warn "held by the breaker as claim #$RESULT"; fi
}

# ------------------------------------------------------------------ prerequisites

command -v stellar >/dev/null || die "the stellar CLI is not installed: https://developers.stellar.org/docs/tools/cli"
CLI_VERSION="$(stellar --version | head -1 | awk '{print $2}')"
case "$CLI_VERSION" in 30.*) ;; *) warn "tested with stellar CLI 30.0.1; you have $CLI_VERSION" ;; esac

printf '%sSluice: an outflow circuit breaker for Soroban, live on Stellar testnet%s\n' "$B" "$RST"
say "A demo vault holds 1 500 XLM. Its rescue() function has a planted bug: anyone can call it"
say "and take everything. The vault pays every outflow through Sluice, limited to 10 % of its"
say "liquidity per hour. Watch what the attacker actually gets."

section "Build the contracts"
if [ "$BUILD" = 1 ]; then
  command -v cargo >/dev/null || die "cargo not found; install Rust or run with --no-build after building elsewhere"
  (cd "$ROOT" && stellar contract build --out-dir "$WASM_DIR" >/dev/null 2>&1) || {
    (cd "$ROOT" && stellar contract build --out-dir "$WASM_DIR"); die "build failed"; }
fi
for w in sluice_breaker sluice_demo_vault; do
  [ -f "$WASM_DIR/$w.wasm" ] || die "missing $WASM_DIR/$w.wasm (build first)"
done
ok "sluice_breaker.wasm and sluice_demo_vault.wasm ready"

section "Create fresh throwaway testnet accounts (friendbot)"
# New keys on every run, so every run starts from 10 000 XLM per account.
for name in admin guardian alice bob attacker loot; do
  st keys generate "sluice-$name" --network "$NET" --fund --overwrite >/dev/null 2>&1 ||
    die "could not create sluice-$name (is friendbot reachable?)"
done
ADMIN="$(st keys address sluice-admin)"
GUARDIAN="$(st keys address sluice-guardian)"
ALICE="$(st keys address sluice-alice)"
BOB="$(st keys address sluice-bob)"
ATTACKER="$(st keys address sluice-attacker)"
LOOT="$(st keys address sluice-loot)"
XLM="$(st contract id asset --asset native --network "$NET" 2>/dev/null)"
say "admin $ADMIN  (protocol governance)"
say "guardian $GUARDIAN  (security on-call: can only stop money)"
say "attacker $ATTACKER, sending loot to $LOOT"

section "Deploy the breaker and the demo vault"
# Deploys a contract; leaves its ID in $DEPLOYED.
deploy() { # <label> <wasm> -- <constructor args...>
  local label="$1" wasm="$2"; shift 3
  local err; err="$(mktemp)"
  DEPLOYED="$(st contract deploy --wasm "$WASM_DIR/$wasm.wasm" --source sluice-admin --network "$NET" -- "$@" 2>"$err" | tail -1)" ||
    { cat "$err" >&2; die "deploy $label failed"; }
  local hash; hash="$(tx_hash "$err")"
  TXS+=("deploy $label|$hash")
  rm -f "$err"
}
deploy breaker sluice_breaker -- --admin "$ADMIN" --guardian "$GUARDIAN"
BREAKER="$DEPLOYED"
ok "breaker  $BREAKER"
deploy vault sluice_demo_vault -- --token "$XLM" --breaker "$BREAKER"
VAULT="$DEPLOYED"
ok "vault    $VAULT"

# The live dashboard for this run, as a file:// link (Windows path under WSL).
DASH_FILE="$ROOT/dashboard/index.html"
command -v wslpath >/dev/null 2>&1 && DASH_FILE="$(wslpath -m "$DASH_FILE")"
[[ "$DASH_FILE" == /* ]] || DASH_FILE="/$DASH_FILE"
DASHBOARD="file://$DASH_FILE?breaker=$BREAKER&vault=$VAULT&token=$XLM"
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

mkdir -p "$(dirname "$OUT_JSON")"
{
  printf '{\n  "network": "%s",\n  "date": "%s",\n' "$NET" "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  printf '  "breaker": "%s",\n  "vault": "%s",\n  "token": "%s",\n' "$BREAKER" "$VAULT" "$XLM"
  printf '  "attacker_gain_stroops": %s,\n  "transactions": [\n' "$LOOT_GAIN"
  for i in "${!TXS[@]}"; do
    sep=","; [ "$i" -eq $((${#TXS[@]} - 1)) ] && sep=""
    printf '    {"step": "%s", "hash": "%s"}%s\n' "${TXS[$i]%%|*}" "${TXS[$i]##*|}" "$sep"
  done
  printf '  ]\n}\n'
} >"$OUT_JSON"
say "Contract IDs and all ${#TXS[@]} transaction hashes: deployments/last-run.json"
