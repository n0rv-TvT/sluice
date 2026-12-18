#!/usr/bin/env bash
# Replay of the YieldBlox oracle drain on Stellar testnet.
#
# On 22 Feb 2026 a lending pool on Blend lost about $10M because it valued
# collateral at the latest price of a market with almost no trading. This
# script rebuilds that failure in miniature: two identical pools, one THIN/XLM
# market, one attacker. Pool A pays borrowers directly. Pool B pays through
# Sluice. The attacker pumps the market with one small trade and borrows all
# that each pool holds.
#
# Usage:   ./scripts/replay.sh [--no-build] [--watch]
#            --no-build  reuse the wasm in target/wasm
#            --watch     wait after deploying, so you can open the live
#                        dashboard for pool B before the attack
# Needs:   stellar CLI 30.x; Rust with the wasm32v1-none target (unless --no-build)
# Network: testnet only. Throwaway keys are created in ./.sluice-cli (gitignored)
#          and funded by friendbot. Takes about 3 minutes.

set -euo pipefail

# shellcheck source=scripts/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"
OUT_JSON="$ROOT/deployments/last-replay.json"

BUILD=1
WATCH=0
for arg in "$@"; do
  case "$arg" in
    --no-build) BUILD=0 ;;
    --watch) WATCH=1 ;;
    -h | --help) sed -n '2,17p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

POOL_SIZE=4000  # XLM the lender supplies to each pool
SEED=10         # THIN and XLM in the market: price 1 XLM
PUMP=90         # XLM the attacker spends to move the price
COLLATERAL=60   # THIN the attacker posts in each pool
LTV_BPS=7500    # pools lend up to 75 % of collateral value

# Errors of the demo lending pool (contracts/demo-lending/src/lib.rs).
POOL_ERRORS=(_ InvalidAmount InvalidConfig InsufficientCollateral InsufficientLiquidity
  InsufficientSupply Overflow)

thin() { fmt_amount "$1" THIN; }
price() { fmt_amount "$(view "$MARKET" -- price | unquote)" "XLM per THIN"; }
limit_in() { fmt_xlm "$(view "$1" -- borrow_limit --user "$ATTACKER" | unquote)"; }
pools() {
  say "pool A (no breaker) holds $(fmt_xlm "$(balance "$POOL_A")")"
  say "pool B (Sluice)     holds $(fmt_xlm "$(balance "$POOL_B")")"
}
status() { breaker_status "$BREAKER" "$POOL_B" "$XLM" "pool B"; }

# ------------------------------------------------------------------ prerequisites

require_cli

printf '%sSluice: replaying the YieldBlox oracle drain on Stellar testnet%s\n' "$B" "$RST"
say "Two identical lending pools hold $POOL_SIZE XLM each and value THIN collateral at the"
say "latest price of a thin THIN/XLM market. Pool A pays borrowers directly, like the"
say "drained pool did. Pool B pays through Sluice, 10 % of its liquidity per hour."

section "Build the contracts"
build_contracts "$BUILD" sluice_breaker sluice_demo_market sluice_demo_lending

section "Create fresh throwaway testnet accounts (friendbot)"
fresh_keys admin guardian issuer lender attacker loot
ADMIN="$(key admin)"
GUARDIAN="$(key guardian)"
ISSUER="$(key issuer)"
LENDER="$(key lender)"
ATTACKER="$(key attacker)"
LOOT="$(key loot)"
XLM="$(st contract id asset --asset native --network "$NET" 2>/dev/null)"
say "admin $ADMIN  (pool B's governance)"
say "guardian $GUARDIAN  (security on-call: can only stop money)"
say "issuer $ISSUER  (issues THIN and makes its market)"
say "lender $LENDER"
say "attacker $ATTACKER, sending loot to $LOOT"

section "Issue THIN, a thinly traded token (classic asset + Stellar Asset Contract)"
run_tx "deploy THIN asset contract" -- contract asset deploy --asset "THIN:$ISSUER" --source sluice-issuer --network "$NET"
THIN="$(printf '%s\n' "$RESULT" | tail -1)"
ok "THIN     $THIN"
run_tx "attacker trusts THIN" -- tx new change-trust --line "THIN:$ISSUER" --source sluice-attacker --network "$NET"
send "issuer sends attacker THIN" sluice-issuer "$THIN" -- mint --to "$ATTACKER" --amount "$(units $((2 * COLLATERAL)))"
say "The attacker holds $(thin "$(token_balance "$THIN" "$ATTACKER")"), worth about $((2 * COLLATERAL)) XLM at the fair price."

section "Deploy the breaker, the market and the two pools"
deploy breaker sluice_breaker -- --admin "$ADMIN" --guardian "$GUARDIAN"
BREAKER="$DEPLOYED"
ok "breaker  $BREAKER"
deploy market sluice_demo_market -- --base "$THIN" --quote "$XLM"
MARKET="$DEPLOYED"
ok "market   $MARKET"
deploy "pool A" sluice_demo_lending -- --collateral "$THIN" --asset "$XLM" --oracle "$MARKET" --ltv_bps "$LTV_BPS"
POOL_A="$DEPLOYED"
ok "pool A   $POOL_A  (no breaker)"
deploy "pool B" sluice_demo_lending -- --collateral "$THIN" --asset "$XLM" --oracle "$MARKET" --breaker "\"$BREAKER\"" --ltv_bps "$LTV_BPS"
POOL_B="$DEPLOYED"
ok "pool B   $POOL_B  (pays through Sluice)"

dashboard_link "$BREAKER" "$POOL_B" "$XLM" pool
say "Watch pool B live in a browser:"
say "$DASHBOARD"
if [ "$WATCH" -eq 1 ]; then
  read -r -p "   Press Enter when the dashboard is open... " _
fi

section "Admin protects pool B: 10 % of liquidity per hour, floor 50 XLM, hold ${HOLD}s, cooldown 1 h"
send "protect pool B" sluice-admin "$BREAKER" -- set_protected --protocol "$POOL_B" --enabled true
LIMIT="{\"max_bps\":1000,\"min_allowance\":\"$(xlm 50)\",\"window\":3600,\"hold_period\":$HOLD,\"cooldown\":3600}"
send "set limit" sluice-admin "$BREAKER" -- set_limit --protocol "$POOL_B" --token "$XLM" --limit "$LIMIT"

section "The issuer opens the THIN/XLM market with $SEED THIN and $SEED XLM"
send "seed market" sluice-issuer "$MARKET" -- seed --provider "$ISSUER" --base_amount "$(units $SEED)" --quote_amount "$(xlm $SEED)"
say "price: $(price). That is all the liquidity THIN has."

section "The lender supplies $POOL_SIZE XLM to each pool"
send "lender supplies pool A" sluice-lender "$POOL_A" -- supply --lender "$LENDER" --amount "$(xlm $POOL_SIZE)"
send "lender supplies pool B" sluice-lender "$POOL_B" -- supply --lender "$LENDER" --amount "$(xlm $POOL_SIZE)"
pools

section "The attacker posts $COLLATERAL THIN of collateral in each pool"
send "attacker posts collateral in A" sluice-attacker "$POOL_A" -- deposit_collateral --user "$ATTACKER" --amount "$(units $COLLATERAL)"
send "attacker posts collateral in B" sluice-attacker "$POOL_B" -- deposit_collateral --user "$ATTACKER" --amount "$(units $COLLATERAL)"
say "At the fair price, $COLLATERAL THIN lets the attacker borrow $(limit_in "$POOL_A") from each pool."

section "The attacker pumps THIN with one $PUMP XLM buy"
LOOT_START="$(balance "$LOOT")"
send "attacker pumps THIN" sluice-attacker "$MARKET" -- buy --buyer "$ATTACKER" --quote_in "$(xlm $PUMP)" --min_base_out 0
say "price: $(price)"
warn "Both pools read this price as is: no median, no time average, no volume check."
say "The same $COLLATERAL THIN now lets the attacker borrow $(limit_in "$POOL_A") from each pool."

section "Attack on pool A (no breaker): borrow all $POOL_SIZE XLM"
send "attacker borrows all of pool A" sluice-attacker "$POOL_A" -- borrow --user "$ATTACKER" --to "$LOOT" --amount "$(xlm $POOL_SIZE)"
held_or_paid
pools
say "The lender tries to get their money back from pool A:"
ERR_TABLE=POOL_ERRORS expect_fail "lender withdraws from A" sluice-lender "$POOL_A" -- withdraw --lender "$LENDER" --to "$LENDER" --amount "$(xlm 1)"
LOOT_AFTER_A="$(balance "$LOOT")"

section "Attack on pool B (Sluice): same borrow, done the smart way"
ALLOWANCE="$(json_field "$(view "$BREAKER" -- status --protocol "$POOL_B" --token "$XLM")" allowance)"
say "The breaker's limit is public, so the attacker first borrows exactly the allowance:"
send "attacker borrows the allowance from B" sluice-attacker "$POOL_B" -- borrow --user "$ATTACKER" --to "$LOOT" --amount "$ALLOWANCE"
held_or_paid
REST=$(($(xlm $POOL_SIZE) - ALLOWANCE))
say "Then the remaining $(fmt_xlm "$REST"):"
send "attacker borrows the rest of B" sluice-attacker "$POOL_B" -- borrow --user "$ATTACKER" --to "$LOOT" --amount "$REST"
held_or_paid; CLAIM="$RESULT"
[ "$CLAIM" != "null" ] || die "expected the second borrow to be held"
status

section "The guardian freezes the held loan; the admin sends it back to pool B"
send "guardian freezes the claim" sluice-guardian "$BREAKER" -- freeze --caller "$GUARDIAN" --id "$CLAIM"
say "The attacker tries to collect it:"
expect_fail "attacker claim" sluice-attacker "$BREAKER" -- claim --id "$CLAIM"
send "admin refunds pool B" sluice-admin "$BREAKER" -- refund --id "$CLAIM"
status

LOOT_END="$(balance "$LOOT")"
TAKEN_A=$((LOOT_AFTER_A - LOOT_START))
TAKEN_B=$((LOOT_END - LOOT_AFTER_A))
LEFT_A="$(balance "$POOL_A")"
LEFT_B="$(balance "$POOL_B")"
SUPPLIED=$(xlm $POOL_SIZE)
pct() { awk -v a="$1" -v b="$2" 'BEGIN { printf "%.0f %%", 100 * a / b }'; }
row() { printf '   %-22s %22s %22s\n' "$1" "$2" "$3"; }

section "Result"
row "" "pool A (no breaker)" "pool B (Sluice)"
row "supplied by lenders" "$(fmt_xlm "$SUPPLIED")" "$(fmt_xlm "$SUPPLIED")"
row "taken by the attacker" "$(fmt_xlm "$TAKEN_A")" "$(fmt_xlm "$TAKEN_B")"
row "still in the pool" "$(fmt_xlm "$LEFT_A")" "$(fmt_xlm "$LEFT_B")"
row "lenders lost" "$(pct $((SUPPLIED - LEFT_A)) "$SUPPLIED")" "$(pct $((SUPPLIED - LEFT_B)) "$SUPPLIED")"
say ""
say "The attacker spent $PUMP XLM on the pump and $((2 * COLLATERAL)) THIN (about $((2 * COLLATERAL)) XLM) of collateral."
say "YieldBlox lost about \$10M to this pattern. With pool B's limit, the first hour would have"
say "let out about a tenth of the pool's liquidity and held the rest for the team to freeze."
say ""
say "breaker  $BREAKER"
say "market   $MARKET"
say "pool A   $POOL_A"
say "pool B   $POOL_B"
say "THIN     $THIN"
say "XLM      $XLM (native)"
say "Dashboard (pool B): $DASHBOARD"

write_run_json "$OUT_JSON" "\"breaker\": \"$BREAKER\",
  \"market\": \"$MARKET\",
  \"pool_a_no_breaker\": \"$POOL_A\",
  \"pool_b_sluice\": \"$POOL_B\",
  \"thin_token\": \"$THIN\",
  \"xlm_token\": \"$XLM\",
  \"taken_from_pool_a_stroops\": $TAKEN_A,
  \"taken_from_pool_b_stroops\": $TAKEN_B"
say "Contract IDs and all ${#TXS[@]} transaction hashes: deployments/last-replay.json"
