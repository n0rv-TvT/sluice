# Shared helpers for the Sluice testnet scripts. Sourced, not run:
#   source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
# Testnet only. Keys live in ./.sluice-cli (gitignored).

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CFG="$ROOT/.sluice-cli"
NET="testnet"
WASM_DIR="$ROOT/target/wasm"
HOLD="${SLUICE_HOLD_SECONDS:-60}"
EXPLORER="https://stellar.expert/explorer/testnet"
STROOPS=10000000 # 1 XLM (7 decimals; every token here uses 7)
ADMIN_KEY="sluice-admin" # deploys contracts and pays for read-only calls

# ------------------------------------------------------------------ output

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

units() { echo $(($1 * STROOPS)); }      # whole tokens -> stroops
xlm() { units "$1"; }
fmt_amount() { awk -v s="$1" -v c="$2" 'BEGIN { printf "%.2f %s", s / 1e7, c }'; }
fmt_xlm() { fmt_amount "$1" XLM; }
fmt_time() { date -u -d "@$1" +%H:%M:%SZ 2>/dev/null || date -u -r "$1" +%H:%M:%SZ; }
json_field() { printf '%s' "$1" | sed -E "s/.*\"$2\":\"?(-?[0-9]+)\"?.*/\1/"; }
unquote() { tr -d '"'; }

# Sluice breaker errors (contracts/breaker/src/errors.rs).
ERRORS=(_ NotProtected NotConfigured InvalidAmount InvalidLimit NotReceived RateLimited Tripped
  ClaimNotFound ClaimNotReady ClaimFrozen AlreadyFrozen Unauthorized NoPendingAdmin
  InvalidRecipient InvalidDuration Overflow)

# ------------------------------------------------------------------ stellar CLI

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

TXS=() # "label|hash", written to the run's JSON record

# Runs any CLI command that sends a transaction, and records its hash.
# Usage: run_tx <label> -- <stellar args...>. Leaves stdout in $RESULT.
run_tx() {
  local label="$1"; shift 2
  local err; err="$(mktemp)"
  if ! RESULT="$(st "$@" 2>"$err")"; then
    cat "$err" >&2; rm -f "$err"; die "$label failed"
  fi
  local hash; hash="$(tx_hash "$err")"
  # Classic operations (tx new ...) print their hash on stdout instead.
  [ -n "$hash" ] || hash="$(printf '%s\n' "$RESULT" | grep -oE '^[0-9a-f]{64}$' | tail -1 || true)"
  local events; events="$(event_names "$err")"
  rm -f "$err"
  TXS+=("$label|$hash")
  [ -n "$events" ] && say "${DIM}events: $events${RST}"
  [ -n "$hash" ] && say "${DIM}tx: $EXPLORER/tx/$hash${RST}"
  return 0
}

# Sends a contract call. Prints the events it emitted and a link.
# Usage: send <label> <source key> <contract id> -- <fn> [args...]
# The call's return value is left in $RESULT.
send() {
  local label="$1" source="$2" id="$3"; shift 4
  run_tx "$label" -- contract invoke --id "$id" --source "$source" --network "$NET" -- "$@"
}

# A call that must fail. Prints the reason. Nothing is sent: the CLI stops at
# simulation, so a failed call leaves no transaction behind.
# Usage: [ERR_TABLE=<array name>] expect_fail <label> <source key> <contract id> -- <fn> [args...]
# ERR_TABLE names the array that maps the contract's error codes (default ERRORS).
expect_fail() {
  local label="$1" source="$2" id="$3"; shift 4
  local out
  if out="$(st contract invoke --id "$id" --source "$source" --network "$NET" -- "$@" 2>&1)"; then
    die "$label unexpectedly succeeded"
  fi
  local code; code="$(printf '%s' "$out" | grep -oE 'Error\(Contract, #[0-9]+\)' | head -1 | grep -oE '[0-9]+' || true)"
  if [ -n "$code" ]; then
    local name; eval "name=\${${ERR_TABLE:-ERRORS}[$code]:-unknown}"
    ok "rejected: $name (contract error #$code)"
  elif printf '%s' "$out" | grep -qE 'Error\(Auth|Missing signing key'; then
    ok "rejected: the contract requires the admin's signature, which this key cannot give"
  else
    ok "rejected: $(printf '%s' "$out" | grep -m1 -i error)"
  fi
}

view() { # read-only call, prints JSON. Usage: view <contract id> -- <fn> [args...]
  local id="$1"; shift 2
  st contract invoke --id "$id" --source "$ADMIN_KEY" --network "$NET" --send=no -- "$@" 2>/dev/null
}

token_balance() { view "$1" -- balance --id "$2" | unquote; } # <token> <holder>
balance() { token_balance "$XLM" "$1"; }                        # XLM of <holder>

held_or_paid() {
  if [ "$RESULT" = "null" ]; then ok "paid at once"; else warn "held by the breaker as claim #$RESULT"; fi
}

# One line of breaker state for a protected contract.
# Usage: breaker_status <breaker> <protocol> <token> <label>
breaker_status() {
  local s; s="$(view "$1" -- status --protocol "$2" --token "$3")"
  local until; until="$(json_field "$s" tripped_until)"
  local state="${GRN}open${RST}"
  [ "$until" != "0" ] && state="${RED}TRIPPED until $(fmt_time "$until")${RST}"
  say "breaker: $state | allowance $(fmt_xlm "$(json_field "$s" allowance)") | sent this window $(fmt_xlm "$(json_field "$s" used)") | in escrow $(fmt_xlm "$(json_field "$s" escrowed)")"
  say "$4 balance: $(fmt_xlm "$(token_balance "$3" "$2")")"
}

# ------------------------------------------------------------------ setup steps

require_cli() {
  command -v stellar >/dev/null || die "the stellar CLI is not installed: https://developers.stellar.org/docs/tools/cli"
  local version; version="$(stellar --version | head -1 | awk '{print $2}')"
  case "$version" in 30.*) ;; *) warn "tested with stellar CLI 30.0.1; you have $version" ;; esac
}

# Usage: build_contracts <build 0|1> <wasm name...>
build_contracts() {
  local build="$1"; shift
  if [ "$build" = 1 ]; then
    command -v cargo >/dev/null || die "cargo not found; install Rust or run with --no-build after building elsewhere"
    (cd "$ROOT" && stellar contract build --out-dir "$WASM_DIR" >/dev/null 2>&1) || {
      (cd "$ROOT" && stellar contract build --out-dir "$WASM_DIR"); die "build failed"; }
  fi
  local w
  for w in "$@"; do
    [ -f "$WASM_DIR/$w.wasm" ] || die "missing $WASM_DIR/$w.wasm (build first)"
  done
  ok "$(printf '%s.wasm ' "$@")ready"
}

# New friendbot-funded keys sluice-<name> on every run, so every run starts
# from 10 000 XLM per account.
fresh_keys() {
  local name
  for name in "$@"; do
    st keys generate "sluice-$name" --network "$NET" --fund --overwrite >/dev/null 2>&1 ||
      die "could not create sluice-$name (is friendbot reachable?)"
  done
}

key() { st keys address "sluice-$1"; }

# Deploys a contract as $ADMIN_KEY; leaves its ID in $DEPLOYED.
# Usage: deploy <label> <wasm name> -- <constructor args...>
deploy() {
  local label="$1" wasm="$2"; shift 3
  local err; err="$(mktemp)"
  DEPLOYED="$(st contract deploy --wasm "$WASM_DIR/$wasm.wasm" --source "$ADMIN_KEY" --network "$NET" -- "$@" 2>"$err" | tail -1)" ||
    { cat "$err" >&2; rm -f "$err"; die "deploy $label failed"; }
  TXS+=("deploy $label|$(tx_hash "$err")")
  rm -f "$err"
}

# The live dashboard for a protected contract, as a file:// link (a Windows
# path under WSL). Usage: dashboard_link <breaker> <protocol> <token> [name]
dashboard_link() {
  local file="$ROOT/dashboard/index.html"
  command -v wslpath >/dev/null 2>&1 && file="$(wslpath -m "$file")"
  [[ "$file" == /* ]] || file="/$file"
  DASHBOARD="file://$file?breaker=$1&vault=$2&token=$3${4:+&name=$4}"
}

# Writes the run's record: contract IDs, extra fields and every transaction.
# Usage: write_run_json <file> <"key": value, ...>
write_run_json() {
  mkdir -p "$(dirname "$1")"
  {
    printf '{\n  "network": "%s",\n  "date": "%s",\n' "$NET" "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    printf '  %s,\n  "transactions": [\n' "$2"
    local i sep
    for i in "${!TXS[@]}"; do
      sep=","; [ "$i" -eq $((${#TXS[@]} - 1)) ] && sep=""
      printf '    {"step": "%s", "hash": "%s"}%s\n' "${TXS[$i]%%|*}" "${TXS[$i]##*|}" "$sep"
    done
    printf '  ]\n}\n'
  } >"$1"
}
