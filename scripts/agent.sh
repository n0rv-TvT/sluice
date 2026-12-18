#!/usr/bin/env bash
# Sluice Account on Stellar testnet: a wallet that gives an AI agent a budget.
#
# The owner keeps the main key (on a phone or a hardware wallet). The agent
# gets its own key and may spend up to 20 XLM an hour from the account with
# it. A bigger payment needs the owner's signature too, or waits in a queue
# that the owner can cancel. Then the agent is hijacked and told to send
# everything to an attacker: it gets out what is left of its budget, and the
# rest of the money stays put.
#
# Usage:   ./scripts/agent.sh [--no-build]
#            --no-build  reuse the wasm in target/wasm and the signer in
#                        target/release (or $CARGO_TARGET_DIR/release)
# Needs:   stellar CLI 30.x; Rust with the wasm32v1-none target (unless --no-build)
# Network: testnet only. Throwaway keys are created in ./.sluice-cli (gitignored)
#          and funded by friendbot. Takes about 4 minutes.

set -euo pipefail

# shellcheck source=scripts/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"
OUT_JSON="$ROOT/deployments/last-agent.json"
ADMIN_KEY="sluice-owner"
SIGNER="${CARGO_TARGET_DIR:-$ROOT/target}/release/sluice-sign"

BUILD=1
for arg in "$@"; do
  case "$arg" in
    --no-build) BUILD=0 ;;
    -h | --help) sed -n '2,17p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

FUNDS=1000 # XLM the owner puts in the account
BUDGET=20  # XLM the agent may spend per hour on its own

# Sluice Account errors (contracts/account/src/errors.rs).
ACCOUNT_ERRORS=(_ BadSignatureCount UnknownSigner NotAllowed NoBudget OverBudget InvalidAmount
  InvalidBudget PaymentNotFound PaymentNotReady InvalidDuration InvalidSigner Overflow BadArguments)

# ------------------------------------------------------------------ helpers

latest_ledger() { st ledger latest --network "$NET" | sed -nE 's/^Sequence: ([0-9]+)$/\1/p'; }

# Secret seeds of the named keys, comma-separated, for the signer. They go to
# the signer in its environment, never on a command line.
secrets() {
  local name out=""
  for name in ${1//,/ }; do out="$out${out:+,}$(st keys show "sluice-$name")"; done
  printf '%s' "$out"
}

# Names of the contract events in a `tx send` result, once each, fees left out.
sent_events() {
  { tr -d ' \n' <<<"$1" | grep -oE '"type":"contract","body":\{"v0":\{"topics":\[\{"symbol":"[a-z_]+"' || true; } |
    sed -E 's/.*"symbol":"([a-z_]+)"/\1/' | awk '$0 != "fee" && !seen[$0]++' | paste -sd, - | sed 's/,/, /g'
}

# Why a call failed, from the log of a failed step. The account's own error
# is in the diagnostic events of a verbose simulation, tagged with its
# contract ID; anything else (a token's error, a CLI error) is not a refusal
# by the account. Sets $REASON and $REFUSED (1 if the account refused).
refusal() {
  local code
  code="$(grep -oE "\"contract_id\":\"$ACCOUNT\",\"type\":\"diagnostic\",\"body\":\{\"v0\":\{\"topics\":\[\{\"symbol\":\"error\"\},\{\"error\":\{\"contract\":[0-9]+" "$1" |
    head -1 | grep -oE '[0-9]+$' || true)"
  if [ -n "$code" ]; then
    REFUSED=1
    REASON="${ACCOUNT_ERRORS[$code]:-unknown} (account error #$code)"
  else
    REFUSED=0
    REASON="$(grep -m1 -iE 'error' "$1" || echo "unknown error")"
  fi
}

# Prepares a call that needs the account's authorization. The CLI signs only
# for its own keys, not for a contract account, so this takes four steps:
#   1. simulate the call, which records what the account must authorize;
#   2. sign those authorizations with the account's keys (tools/sign);
#   3. simulate again: now the network runs the account's __check_auth, so a
#      call the account refuses fails here, and the fee covers the check;
#   4. sign the transaction as the fee payer.
# Usage: account_prepare <payer> <signers> <contract id> -- <fn> [args...]
#   signers: key names, comma-separated (agent, owner or agent,owner)
# Leaves the transaction in $SIGNED, or the reason it failed in $REASON.
account_prepare() {
  local payer="sluice-$1" signers="$2" id="$3"; shift 4
  local err x valid_until
  err="$(mktemp)"
  valid_until=$(($(latest_ledger) + 60)) # about 5 minutes
  if x="$(st contract invoke --id "$id" --source "$payer" --network "$NET" --build-only -- "$@" 2>"$err")" &&
    x="$(printf '%s' "$x" | st tx simulate -v --source-account "$payer" --network "$NET" 2>"$err")" &&
    x="$(printf '%s' "$x" | SLUICE_SIGNING_KEYS="$(secrets "$signers")" "$SIGNER" tx --account "$ACCOUNT" --valid-until "$valid_until" 2>"$err")" &&
    x="$(printf '%s' "$x" | st tx simulate -v --source-account "$payer" --network "$NET" 2>"$err")" &&
    SIGNED="$(printf '%s' "$x" | st tx sign --sign-with-key "$payer" --network "$NET" 2>"$err")"; then
    rm -f "$err"
    return 0
  fi
  refusal "$err"
  rm -f "$err"
  return 1
}

# Sends a call that needs the account's authorization. Fails the run if the
# account refuses it. The call's result is left in $RESULT (JSON).
# Usage: account_send <label> <payer> <signers> <contract id> -- <fn> [args...]
account_send() {
  local label="$1"; shift
  account_prepare "$@" || die "$label was refused: $REASON"
  local hash err events
  hash="$(printf '%s' "$SIGNED" | st tx hash --network "$NET")"
  err="$(mktemp)"
  if ! RESULT="$(printf '%s' "$SIGNED" | st tx send --network "$NET" 2>"$err")" ||
    ! grep -qE '"status": *"SUCCESS"' <<<"$RESULT"; then
    cat "$err" >&2; rm -f "$err"; die "$label failed"
  fi
  rm -f "$err"
  TXS+=("$label|$hash")
  events="$(sent_events "$RESULT")"
  [ -n "$events" ] && say "${DIM}events: $events${RST}"
  say "${DIM}tx: $EXPLORER/tx/$hash${RST}"
}

# A call the account must refuse. Prints why. Nothing is sent: the refusal
# comes from the simulation, so it leaves no transaction behind.
# Usage: account_refuses <label> <payer> <signers> <contract id> -- <fn> [args...]
account_refuses() {
  local label="$1"; shift
  if account_prepare "$@"; then die "$label: the account accepted it"; fi
  [ "$REFUSED" = 1 ] || die "$label failed, but not because the account refused it: $REASON"
  ok "refused: $REASON"
}

returned_u64() { tr -d ' \n' <<<"$RESULT" | grep -oE '"return_value":\{"u64":"?[0-9]+' | grep -oE '[0-9]+$'; }

spending() {
  local s; s="$(view "$ACCOUNT" -- spending --token "$XLM")"
  say "agent budget: spent $(fmt_xlm "$(json_field "$s" spent)") of $(fmt_xlm "$(json_field "$s" budget)") this hour, $(fmt_xlm "$(json_field "$s" remaining)") left"
}
holdings() { say "account holds $(fmt_xlm "$(balance "$ACCOUNT")")"; }
queued() {
  local p; p="$(view "$ACCOUNT" -- payment --id "$1")"
  if [ "$p" = "null" ]; then say "payment #$1: none"; return; fi
  say "payment #$1: $(fmt_xlm "$(json_field "$p" amount)") waiting until $(fmt_time "$(json_field "$p" release_at)")"
}

# ------------------------------------------------------------------ prerequisites

require_cli

printf '%s%s%s\n' "$B" "Sluice Account: an AI agent's wallet with a budget, on Stellar testnet" "$RST"
say "The owner keeps the main key. The agent gets its own key and a budget of"
say "$BUDGET XLM an hour. More needs the owner's signature, or waits ${HOLD}s in a queue"
say "the owner can cancel."

section "Build the contracts and the signer"
build_contracts "$BUILD" sluice_account sluice_demo_market
if [ "$BUILD" = 1 ]; then
  (cd "$ROOT" && cargo build --release --quiet -p sluice-sign) || die "could not build tools/sign"
fi
[ -x "$SIGNER" ] || die "missing $SIGNER (build it with: cargo build --release -p sluice-sign)"
ok "sluice-sign ready (signs the account's authorizations)"

section "Create fresh throwaway testnet accounts (friendbot)"
fresh_keys owner agent shop attacker issuer
OWNER="$(key owner)"
AGENT="$(key agent)"
SHOP="$(key shop)"
ATTACKER="$(key attacker)"
ISSUER="$(key issuer)"
XLM="$(st contract id asset --asset native --network "$NET" 2>/dev/null)"
OWNER_KEY="$("$SIGNER" pubkey "$OWNER")"
AGENT_KEY="$("$SIGNER" pubkey "$AGENT")"
say "owner $OWNER  (the person: keeps the main key)"
say "agent $AGENT  (an AI agent's hot key; also pays the agent's fees)"
say "shop $SHOP  (a merchant the agent pays)"
say "attacker $ATTACKER"
say "issuer $ISSUER  (issues THIN and opens a THIN/XLM market)"
ATTACKER_START="$(balance "$ATTACKER")"

section "The owner deploys a Sluice Account and puts $FUNDS XLM in it"
deploy account sluice_account -- --owner "$OWNER_KEY" --hold_period "$HOLD"
ACCOUNT="$DEPLOYED"
ok "account  $ACCOUNT"
send "owner funds the account" sluice-owner "$XLM" -- transfer --from "$OWNER" --to "$ACCOUNT" --amount "$(xlm $FUNDS)"
holdings

section "The owner adds the agent's key with a budget of $BUDGET XLM an hour"
account_send "owner adds the agent" owner owner "$ACCOUNT" -- add_agent --key "$AGENT_KEY"
account_send "owner sets the budget" owner owner "$ACCOUNT" -- \
  set_budget --token "$XLM" --budget "{\"amount\":\"$(xlm $BUDGET)\",\"window\":3600}"
spending

section "The agent pays the shop 5 XLM, signing with its own key only"
account_send "agent pays the shop 5 XLM" agent agent "$XLM" -- transfer --from "$ACCOUNT" --to "$SHOP" --amount "$(xlm 5)"
spending

section "The agent buys THIN on a market the owner allows"
run_tx "deploy THIN asset contract" -- contract asset deploy --asset "THIN:$ISSUER" --source sluice-issuer --network "$NET"
THIN="$(printf '%s\n' "$RESULT" | tail -1)"
deploy market sluice_demo_market -- --base "$THIN" --quote "$XLM"
MARKET="$DEPLOYED"
ok "market   $MARKET"
send "issuer opens the market" sluice-issuer "$MARKET" -- seed --provider "$ISSUER" --base_amount "$(units 100)" --quote_amount "$(xlm 100)"
say "The agent may call only the contracts the owner allows:"
account_refuses "agent buys THIN before the owner allows the market" agent agent "$MARKET" -- \
  buy --buyer "$ACCOUNT" --quote_in "$(xlm 5)" --min_base_out 0
account_send "owner allows the market" owner owner "$ACCOUNT" -- set_allowed --contract "$MARKET" --allowed true
account_send "agent buys THIN for 5 XLM" agent agent "$MARKET" -- buy --buyer "$ACCOUNT" --quote_in "$(xlm 5)" --min_base_out 0
say "The agent called only the market, but the 5 XLM the market took from the account"
say "count against the budget all the same:"
spending
say "account holds $(fmt_amount "$(token_balance "$THIN" "$ACCOUNT")" THIN)"

section "A 100 XLM invoice: too big for the agent alone"
say "The agent tries to pay it alone:"
account_refuses "agent pays 100 XLM alone" agent agent "$XLM" -- transfer --from "$ACCOUNT" --to "$SHOP" --amount "$(xlm 100)"
say "With the owner's signature too, it is paid at once, and leaves the agent's budget alone:"
account_send "agent and owner pay 100 XLM" agent agent,owner "$XLM" -- transfer --from "$ACCOUNT" --to "$SHOP" --amount "$(xlm 100)"
spending
say "When the owner is not around, the agent queues the payment instead:"
account_send "agent queues 50 XLM to the shop" agent agent "$ACCOUNT" -- queue --token "$XLM" --to "$SHOP" --amount "$(xlm 50)"
SHOP_ID="$(returned_u64)" || die "queue returned no payment id"
queued "$SHOP_ID"
say "Nobody can pay it out before the hold ends:"
ERR_TABLE=ACCOUNT_ERRORS expect_fail "execute #$SHOP_ID early" sluice-shop "$ACCOUNT" -- execute --id "$SHOP_ID"

section "The agent is hijacked: a poisoned prompt says to send everything to the attacker"
ALL="$(balance "$ACCOUNT")"
say "It tries to send all $(fmt_xlm "$ALL"):"
account_refuses "hijacked agent sends everything" agent agent "$XLM" -- transfer --from "$ACCOUNT" --to "$ATTACKER" --amount "$ALL"
say "So it sends what is left of its budget:"
account_send "hijacked agent sends the rest of its budget" agent agent "$XLM" -- transfer --from "$ACCOUNT" --to "$ATTACKER" --amount "$(xlm 10)"
spending
say "Not even 1 XLM more:"
account_refuses "hijacked agent sends 1 XLM more" agent agent "$XLM" -- transfer --from "$ACCOUNT" --to "$ATTACKER" --amount "$(xlm 1)"
say "It tries to let the attacker pull the money later:"
APPROVE_UNTIL=$(($(latest_ledger) + 1000))
account_refuses "hijacked agent approves the attacker" agent agent "$XLM" -- \
  approve --from "$ACCOUNT" --spender "$ATTACKER" --amount "$ALL" --live_until_ledger "$APPROVE_UNTIL"
say "It tries to raise its own budget:"
account_refuses "hijacked agent raises its budget" agent agent "$ACCOUNT" -- \
  set_budget --token "$XLM" --budget "{\"amount\":\"$(xlm $FUNDS)\",\"window\":3600}"
REST="$(balance "$ACCOUNT")"
say "It queues the other $(fmt_xlm "$REST") to the attacker, which has to wait ${HOLD}s:"
account_send "hijacked agent queues the rest" agent agent "$ACCOUNT" -- queue --token "$XLM" --to "$ATTACKER" --amount "$REST"
ATTACK_ID="$(returned_u64)" || die "queue returned no payment id"
queued "$ATTACK_ID"

section "The owner sees the queued payment, cancels it and removes the agent's key"
account_send "owner cancels #$ATTACK_ID" owner owner "$ACCOUNT" -- cancel --id "$ATTACK_ID"
queued "$ATTACK_ID"
account_send "owner removes the agent" owner owner "$ACCOUNT" -- remove_agent --key "$AGENT_KEY"
say "The agent's key no longer signs anything:"
account_refuses "removed agent sends 1 XLM" agent agent "$XLM" -- transfer --from "$ACCOUNT" --to "$ATTACKER" --amount "$(xlm 1)"

section "After the hold, anyone can pay out what the owner left in the queue"
RELEASE="$(json_field "$(view "$ACCOUNT" -- payment --id "$SHOP_ID")" release_at)"
WAIT=$((RELEASE - $(date +%s) + 10))
if [ "$WAIT" -gt 0 ]; then
  say "waiting ${WAIT}s for #$SHOP_ID's hold to end..."
  sleep "$WAIT"
fi
send "shop executes #$SHOP_ID" sluice-shop "$ACCOUNT" -- execute --id "$SHOP_ID"
ok "#$SHOP_ID paid: the shop got its 50 XLM"
say "The cancelled payment cannot be paid out:"
ERR_TABLE=ACCOUNT_ERRORS expect_fail "execute cancelled #$ATTACK_ID" sluice-shop "$ACCOUNT" -- execute --id "$ATTACK_ID"

section "Result"
LEFT="$(balance "$ACCOUNT")"
TAKEN="$(($(balance "$ATTACKER") - ATTACKER_START))"
say "The owner put $FUNDS XLM in the account. The shop was paid 155 XLM and the agent"
say "bought 5 XLM of THIN. The hijacked agent tried to send all $(fmt_xlm "$ALL"), queued"
say "$(fmt_xlm "$REST") more, and got out $(fmt_xlm "$TAKEN"): the rest of its hourly budget."
ok "account holds $(fmt_xlm "$LEFT")"
say ""
say "account  $ACCOUNT"
say "market   $MARKET"
say "THIN     $THIN"
say "XLM      $XLM (native)"

write_run_json "$OUT_JSON" "\"account\": \"$ACCOUNT\",
  \"market\": \"$MARKET\",
  \"thin_token\": \"$THIN\",
  \"xlm_token\": \"$XLM\",
  \"owner\": \"$OWNER\",
  \"agent\": \"$AGENT\",
  \"taken_by_attacker_stroops\": $TAKEN,
  \"left_in_account_stroops\": $LEFT"
say "Contract IDs and all ${#TXS[@]} transaction hashes: deployments/last-agent.json"
