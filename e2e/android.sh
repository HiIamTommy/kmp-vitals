#!/usr/bin/env bash
# E2E test Vitals na Android emulátoru.
#
#   e2e/android.sh PROJEKT APP_ID ACTIVITY
#
# Čeká běžící emulátor (adb). Projde check, devices, run (výchozí, --variant, --release,
# --device se startem vypnutého emulátoru), logs, crash, test, build, lint, deps, ci,
# daemons, clean a cache.

PROJECT=$(cd "$1" && pwd)
APP_ID=$2
ACTIVITY=$3
HERE=$(cd "$(dirname "$0")" && pwd)
E2E_TITLE="Android e2e ($(basename "$PROJECT"))"
source "$HERE/lib.sh"
cd "$PROJECT"

app_running() {
    adb shell pidof "$1" >/dev/null 2>&1
}

stop_app() {
    adb shell am force-stop "$1" >/dev/null 2>&1 || true
}

flavored=false
[[ -f app/build.gradle.kts ]] && grep -q productFlavors app/build.gradle.kts && flavored=true

# --- Statická část ---
expect_check_clean android
vt check 0 check
expect_out "check vypíše skóre" "[0-9]+/100|skóre|Skóre"
vt rules 0 rules
vt rules-json 0 rules --json
expect_json "rules --json je seznam pravidel" 'length > 50'

vt run-list 0 run --list
expect_out "run --list ukáže Android" "Android"
if $flavored; then
    expect_out "run --list ukáže varianty s flavory" "freeDebug"
    expect_out "run --list ukáže pro variantu" "proDebug"
fi

# --- Zařízení ---
vt devices 0 devices
expect_out "devices ukáže emulátor" "emulator-[0-9]+"
vt devices-json 0 devices --json
expect_json "devices --json má běžící Android emulátor" \
    'map(select(.platform == "android" and .kind == "emulator" and .online)) | length >= 1'
SERIAL=$(jq -r 'map(select(.platform == "android" and .online))[0].id' "$LAST_OUT")
AVD=$(jq -r 'map(select(.platform == "android" and .online))[0].name' "$LAST_OUT")
echo "Emulátor: $SERIAL ($AVD)"

# --- Spuštění ---
stop_app "$APP_ID"
vt run 0 run
expect_out "run oznámí, co spouští" "Android"
if wait_for 30 app_running "$APP_ID"; then ok "run: aplikace $APP_ID běží"; else bad "run: aplikace $APP_ID neběží"; fi

vt run-android 0 run android --no-check
if wait_for 30 app_running "$APP_ID"; then ok "run android: aplikace běží"; else bad "run android: aplikace neběží"; fi

# --- Logy ---
vt_bg logs 15 logs android
expect_out "logs android ukáže logy aplikace" "VITALS_E2E_TICK"
expect_no_out "logs android neukáže cizí procesy (jen PID aplikace)" "SurfaceFlinger|wpa_supplicant|netd"

vt_bg logs-grep 10 logs android --grep 'TICK [0-9]*[05]$' --level i
expect_out "logs --grep filtruje" "VITALS_E2E_TICK [0-9]*[05]"
expect_no_out "logs --grep vyřadí nevyhovující řádky" "VITALS_E2E_TICK [0-9]*[1-46-9]$"

VT_BG_DURING="adb shell am force-stop $APP_ID; sleep 2; adb shell monkey -p $APP_ID -c android.intent.category.LAUNCHER 1 >/dev/null" \
    vt_bg logs-restart 15 logs android --level i
expect_out "logs android sleduje aplikaci i po restartu" "VITALS_E2E_STARTED|VITALS_E2E_TICK"
unset VT_BG_DURING

# --- Pád ---
adb logcat -b crash -c || true
vt crash-empty 0 crash android
expect_out "crash bez pádu řekne, že žádný není" "Žádný pád"
adb shell am start -n "$APP_ID/$ACTIVITY" --ez crash true >/dev/null
sleep 5
vt crash 0 crash android
expect_out "crash android ukáže výjimku" "VITALS_E2E_CRASH"
expect_out "crash android ukáže stack trace" "Crasher"
vt crash-json 0 crash android --json
expect_json "crash --json má pád aplikace" \
    "(.app_id == \"$APP_ID\") and (.crashes | length == 1)"
expect_json "crash --json obsahuje zprávu výjimky" '.crashes[0] | tostring | contains("VITALS_E2E_CRASH")'
adb shell am start -n "$APP_ID/$ACTIVITY" --ez crash true >/dev/null
sleep 5
vt crash-all 0 crash android --all --json
expect_json "crash --all vrátí oba pády" '.crashes | length >= 2'

# --- Varianty ---
if $flavored; then
    PRO_ID="$APP_ID.pro"
    stop_app "$PRO_ID"
    vt run-variant 0 run android --variant proDebug --no-check
    if wait_for 30 app_running "$PRO_ID"; then ok "run --variant proDebug spustí $PRO_ID"; else bad "run --variant proDebug: $PRO_ID neběží"; fi
    vt_bg logs-variant 10 logs android --variant proDebug
    expect_out "logs --variant sleduje aplikaci se suffixem" "VITALS_E2E_TICK"
    vt run-variant-short 0 run --variant pro --no-check
    vt run-variant-bad 1 run android --variant neexistuje --no-check
    expect_out "neznámá varianta vypíše dostupné" "freeDebug|proDebug"
fi
stop_app "$APP_ID"
vt run-release 0 run android --release --no-check
if wait_for 30 app_running "$APP_ID"; then ok "run --release spustí aplikaci"; else bad "run --release: aplikace neběží"; fi
vt run-device 0 run --device "$SERIAL" --no-check
vt run-device-bad 2 run --device not-a-device --no-check
expect_out "neznámé zařízení ukáže chybu" "not-a-device"

# --- Testy a build ---
vt test 0 test
expect_out "test vypíše výsledky" "test|Test"
vt test-android 0 test android
vt test-all 0 test --all
vt build 0 build
vt build-release 0 build --release
vt build-profile-cached 0 build --profile --top 5
expect_out "build --profile bez práce poradí --rerun-tasks" "rerun-tasks"
vt build-profile 0 build --profile --top 5 -- --rerun-tasks
expect_out "build --profile ukáže nejpomalejší tasky" "Nejpomalejší tasky"
expect_out "build --profile ukáže druhy práce" "Podle druhu práce"
vt gradle 0 gradle help
vt gradle-fail 1 gradle neexistujiciTask
expect_out "selhaný gradle ukáže čitelnou chybu" "neexistujiciTask"

# --- Lint ---
vt lint-json any lint android --json
expect_json "lint android --json je platný JSON" 'type == "object" or type == "array"'
vt lint any lint android
expect_no_out "lint android nespadne na interní chybě" "panicked|nejde spustit"

# --- Závislosti, CI ---
vt deps any deps
expect_out "deps ukáže Kotlin nebo AGP" "kotlin|Kotlin|agp|AGP|com.android"
vt deps-json any deps --json --all
expect_json "deps --json je platný JSON" 'type == "object"'
vt deps-dry any deps --update --dry-run
expect "deps --update --dry-run nic nezměnil" git diff --quiet -- .
vt ci 0 ci --print
expect_out "ci --print vygeneruje GitLab CI" "stages:"
expect_out "GitLab CI volá vitals" "vitals"
vt ci-github 0 ci --github --print
expect_out "ci --github --print vygeneruje workflow" "runs-on"

# --- Daemony, úklid, cache ---
vt daemons-json 0 daemons --json
expect_json "daemons --json je platný JSON" 'type == "object" or type == "array"'
vt daemons-stop 0 daemons stop
vt clean-list 0 clean
vt clean-json 0 clean --json
vt clean-build 0 clean build-dirs --yes
if [[ ! -d app/build && ! -d composeApp/build ]]; then ok "clean build-dirs smazal build složky"; else bad "clean build-dirs nechal build složku"; fi
vt cache 0 cache
vt cache-json 0 cache --json
expect_json "cache --json je platný JSON" 'type == "object" or type == "array"'
vt cache-prune 0 cache prune --dry-run

# --- Vypnutý emulátor: run --device ho nastartuje ---
if [[ ${E2E_COLD_BOOT:-1} == 1 ]]; then
    adb -s "$SERIAL" emu kill || true
    wait_for 60 bash -c "! adb devices | grep -q '$SERIAL'"
    vt devices-off 0 devices --json
    expect_json "devices --json ukáže vypnutý emulátor $AVD" \
        "map(select(.platform == \"android\" and .name == \"$AVD\" and (.online | not))) | length == 1"
    vt run-cold 0 run --device "$AVD" --no-check
    expect_out "run --device nastartuje emulátor" "$AVD"
    if wait_for 60 app_running "$APP_ID"; then ok "run --device: aplikace běží na nově nastartovaném emulátoru"; else bad "run --device: aplikace neběží"; fi
fi

finish
