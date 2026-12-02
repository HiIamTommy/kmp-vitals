# Společné funkce e2e testů Vitals. Načítá se přes `source e2e/lib.sh`.
#
# Proměnné:
#   VITALS      cesta k binárce vitals (výchozí `vitals` v PATH)
#   E2E_OUT     složka pro výstupy příkazů (výchozí e2e-out)

set -uo pipefail

VITALS=${VITALS:-vitals}
E2E_OUT=${E2E_OUT:-$PWD/e2e-out}
mkdir -p "$E2E_OUT"
E2E_PASSED=0
E2E_FAILED=()
LAST_OUT=""
LAST_ERR=""
LAST_RC=0

ok() {
    E2E_PASSED=$((E2E_PASSED + 1))
    echo "✅ $*"
}

bad() {
    E2E_FAILED+=("$*")
    echo "::error::❌ $*"
}

# vt NAME EXPECTED_EXIT ARGS... : spustí `vitals ARGS` v aktuální složce, uloží výstup
# a ověří exit code (`any` = jakýkoli).
vt() {
    local name=$1 want=$2
    shift 2
    LAST_OUT="$E2E_OUT/$name.out"
    LAST_ERR="$E2E_OUT/$name.err"
    echo "::group::[$name] vitals $*"
    local start=$SECONDS
    "$VITALS" --no-color "$@" >"$LAST_OUT" 2>"$LAST_ERR" </dev/null
    LAST_RC=$?
    cat "$LAST_OUT"
    echo "----- stderr -----"
    cat "$LAST_ERR"
    echo "----- exit $LAST_RC, $((SECONDS - start)) s -----"
    echo "::endgroup::"
    if [[ $want == any || $LAST_RC == "$want" ]]; then
        ok "$name: vitals $* (exit $LAST_RC)"
    else
        bad "$name: vitals $* skončil s $LAST_RC, čekal jsem $want"
    fi
}

# vt_bg NAME SECONDS ARGS... : spustí `vitals ARGS` na pozadí, po SECONDS ho ukončí.
# Během čekání spustí příkaz z proměnné VT_BG_DURING (např. restart aplikace).
vt_bg() {
    local name=$1 secs=$2
    shift 2
    LAST_OUT="$E2E_OUT/$name.out"
    LAST_ERR="$E2E_OUT/$name.err"
    echo "::group::[$name] vitals $* (na pozadí, $secs s)"
    "$VITALS" --no-color "$@" >"$LAST_OUT" 2>"$LAST_ERR" </dev/null &
    local pid=$!
    sleep 3
    if [[ -n ${VT_BG_DURING:-} ]]; then
        eval "$VT_BG_DURING" || true
    fi
    sleep "$secs"
    if kill -0 "$pid" 2>/dev/null; then
        pkill -TERM -P "$pid" 2>/dev/null || true
        kill -TERM "$pid" 2>/dev/null || true
        LAST_RC=running
    else
        wait "$pid"
        LAST_RC=$?
    fi
    wait "$pid" 2>/dev/null || true
    head -c 20000 "$LAST_OUT"
    echo "----- stderr -----"
    cat "$LAST_ERR"
    echo "----- stav: $LAST_RC -----"
    echo "::endgroup::"
}

# expect_out NAME REGEX : poslední výstup (stdout i stderr) obsahuje REGEX.
expect_out() {
    if grep -qE -- "$2" "$LAST_OUT" "$LAST_ERR"; then
        ok "$1"
    else
        bad "$1 (ve výstupu chybí /$2/)"
    fi
}

# expect_no_out NAME REGEX : poslední výstup REGEX neobsahuje.
expect_no_out() {
    if grep -qE -- "$2" "$LAST_OUT" "$LAST_ERR"; then
        bad "$1 (ve výstupu je /$2/: $(grep -m1 -E -- "$2" "$LAST_OUT" "$LAST_ERR"))"
    else
        ok "$1"
    fi
}

# expect_json NAME JQ_FILTER : poslední stdout je JSON a filtr vrátí true.
expect_json() {
    local res
    if ! res=$(jq -e "$2" "$LAST_OUT" 2>&1); then
        bad "$1 (jq '$2' → ${res:-false})"
    else
        ok "$1"
    fi
}

# expect NAME CMD... : příkaz uspěje.
expect() {
    local name=$1
    shift
    if "$@" >/dev/null 2>&1; then
        ok "$name"
    else
        bad "$name ($* selhal)"
    fi
}

# wait_for SECONDS CMD... : opakuje příkaz, dokud neuspěje.
wait_for() {
    local secs=$1
    shift
    local end=$((SECONDS + secs))
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then
            return 0
        fi
        sleep 2
    done
    return 1
}

# Bez chyb (severity error) ve `vitals check --json`.
expect_check_clean() {
    vt "$1-check-json" any check --json
    expect_json "$1: check vrací platný JSON se skóre" '.score >= 0 and (.findings | type == "array")'
    local errors
    errors=$(jq -r '.findings[] | select(.severity == "error") | "\(.rule): \(.message)"' "$LAST_OUT" 2>/dev/null)
    if [[ -z $errors ]]; then
        ok "$1: skutečný projekt nemá v check žádnou chybu"
    else
        bad "$1: check hlásí chyby ve funkčním projektu (falešně pozitivní?): $errors"
    fi
    jq -r '.findings[] | "  [\(.severity)] \(.rule): \(.message)"' "$LAST_OUT" 2>/dev/null || true
}

finish() {
    local total=$((E2E_PASSED + ${#E2E_FAILED[@]}))
    {
        echo "### ${E2E_TITLE:-Vitals e2e}: $E2E_PASSED z $total kontrol prošlo"
        # ${pole[@]} prázdného pole je v bash 3.2 (macOS) se `set -u` chyba.
        for f in ${E2E_FAILED[@]+"${E2E_FAILED[@]}"}; do
            echo "- ❌ $f"
        done
    } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
    ((${#E2E_FAILED[@]} == 0))
}
