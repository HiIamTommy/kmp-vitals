#!/usr/bin/env bash
# E2E test Vitals na iOS simulátoru (macOS).
#
#   e2e/ios.sh PROJEKT BUNDLE_ID
#
# PROJEKT je čisté iOS (Xcode projekt v kořeni) nebo KMP (iosApp/ + Gradle). Projde check,
# devices (+ boot), run ios (výchozí simulátor, --device se startem vypnutého, --release,
# --configuration, chybné schéma), logs, logs --console, crash, test, build, lint, clean, cache, ci.

PROJECT=$(cd "$1" && pwd)
BUNDLE=$2
HERE=$(cd "$(dirname "$0")" && pwd)
E2E_TITLE="iOS e2e ($(basename "$PROJECT"))"
source "$HERE/lib.sh"
cd "$PROJECT"

kmp=false
[[ -f settings.gradle.kts ]] && kmp=true

app_running() {
    xcrun simctl spawn "$1" launchctl list 2>/dev/null | grep -q "UIKitApplication:$BUNDLE\["
}

sim_state() {
    xcrun simctl list devices -j | jq -r --arg u "$1" '.devices[][] | select(.udid == $u) | .state'
}

# --- Diagnostika Xcode projektu ---
echo "::group::Xcode projekt"
find . -name project.pbxproj -not -path "*/.vitals/*" -not -path "*/build/*" | while read -r pbx; do
    echo "$pbx"
    grep -nE "INFOPLIST_KEY_|GENERATE_INFOPLIST|PRODUCT_BUNDLE_IDENTIFIER" "$pbx" | head -30
done
echo "::endgroup::"

# --- Statická část ---
expect_check_clean ios
vt rules 0 rules
vt run-list 0 run --list
expect_out "run --list ukáže iOS schéma" "iOS|schéma|Schéma"
expect_out "run --list ukáže konfigurace" "Debug"
expect_out "run --list ukáže Release" "Release"

# --- Simulátory ---
xcrun simctl shutdown all || true
vt devices 0 devices
vt devices-all 0 devices --all --json
expect_json "devices --all --json obsahuje iOS simulátory" \
    'map(select(.platform == "ios" and .kind == "simulator")) | length >= 1'
# Dva iPhony s nejnovějším runtime: jeden na výchozí běh, druhý na --device se startem.
# (macOS má bash 3.2 bez mapfile.)
SIMS=()
while IFS= read -r line; do SIMS+=("$line"); done < <(jq -r '
    map(select(.platform == "ios" and .kind == "simulator" and (.name | startswith("iPhone"))))
    | sort_by(.os | [scan("[0-9]+") | tonumber]) | reverse
    | .[0:2][] | "\(.id)|\(.name)"' "$LAST_OUT")
FIRST=${SIMS[0]:-}
SECOND=${SIMS[1]:-}
SIM1=${FIRST%%|*}
SIM1_NAME=${FIRST#*|}
SIM2=${SECOND%%|*}
SIM2_NAME=${SECOND#*|}
[[ -n $SIM1 ]] || { bad "nenašel jsem žádný iPhone simulátor"; finish; exit 1; }
echo "Simulátory: $SIM1_NAME ($SIM1), $SIM2_NAME ($SIM2)"

vt boot 0 devices boot "$SIM1"
if wait_for 120 bash -c "[[ \$(xcrun simctl list devices -j | jq -r '.devices[][] | select(.udid == \"$SIM1\") | .state') == Booted ]]"; then
    ok "devices boot nastartoval $SIM1_NAME"
else
    bad "devices boot: $SIM1_NAME není Booted ($(sim_state "$SIM1"))"
fi
vt boot-again 0 devices boot "$SIM1"
expect_out "devices boot běžícího simulátoru řekne, že už běží" "už běží"
vt devices-json 0 devices --json
expect_json "devices --json ukáže běžící simulátor" \
    "map(select(.id == \"$SIM1\" and .online)) | length == 1"

# --- Spuštění ---
if $kmp; then
    vt run 0 run ios
else
    vt run 0 run
    expect_out "run v iOS projektu spustí iOS" "iOS"
fi
expect_out "run ios ohlásí běžící aplikaci" "Aplikace běží"
if wait_for 30 app_running "$SIM1"; then
    ok "run ios: $BUNDLE běží v simulátoru"
else
    bad "run ios: $BUNDLE v simulátoru neběží"
    echo "::group::Diagnostika spuštění"
    APP=$(find .vitals/ios-build/Build/Products -maxdepth 2 -name "*.app" | head -1)
    [[ -n $APP ]] && plutil -p "$APP/Info.plist"
    xcrun simctl spawn "$SIM1" launchctl list | grep -i uikitapplication || true
    ls -t ~/Library/Logs/DiagnosticReports | head -3
    IPS=$(ls -t ~/Library/Logs/DiagnosticReports/*.ips 2>/dev/null | head -1)
    [[ -n $IPS ]] && tail -n +2 "$IPS" | jq '{procName, exception, asi, termination}'
    echo "::endgroup::"
fi

vt run-device 0 run ios --device "$SIM1_NAME" --no-check
vt run-scheme-bad any run ios --scheme NeexistujiciSchema --no-check
if [[ $LAST_RC != 0 ]]; then ok "neexistující schéma skončí chybou ($LAST_RC)"; else bad "neexistující schéma skončilo s 0"; fi
expect_out "neexistující schéma ukáže čitelnou chybu" "NeexistujiciSchema"

# --- Logy ---
vt_bg logs 20 logs ios
expect_out "logs ios ukáže os_log aplikace" "VITALS_E2E_TICK"
expect_no_out "logs ios neukáže Swift print (to je --console)" "VITALS_E2E_PRINT"

vt_bg logs-grep 25 logs ios --grep 'TICK [0-9]*[05]$'
expect_out "logs ios --grep filtruje" "VITALS_E2E_TICK [0-9]*[05]"
expect_no_out "logs ios --grep vyřadí ostatní" "VITALS_E2E_TICK [0-9]*[1-46-9]$"

vt_bg logs-console 20 logs ios --console
expect_out "logs ios --console ukáže print aplikace" "VITALS_E2E_PRINT"

# --- Pád ---
xcrun simctl terminate "$SIM1" "$BUNDLE" || true
CRASH_START=$(date '+%Y-%m-%d %H:%M:%S')
xcrun simctl launch "$SIM1" "$BUNDLE" --crash || true
sleep 5
if app_running "$SIM1"; then bad "aplikace s --crash nespadla"; else ok "aplikace s --crash spadla"; fi
crash_found() {
    "$VITALS" --no-color crash ios --json 2>/dev/null | jq -e '.crashes | length >= 1' >/dev/null
}
if wait_for 120 crash_found; then
    ok "crash report se objevil"
else
    bad "crash report se do 120 s neobjevil"
    echo "::group::Diagnostika crash reportů"
    find ~/Library/Logs/DiagnosticReports ~/Library/Logs/CrashReporter \
        ~/Library/Developer/CoreSimulator/Devices/"$SIM1"/data/Library/Logs -maxdepth 3 2>/dev/null | head -50
    /usr/bin/log show --start "$CRASH_START" --style compact \
        --predicate 'process == "ReportCrash" OR process == "osanalyticshelper" OR eventMessage CONTAINS "VitalsE2E"' 2>/dev/null | tail -60
    defaults read com.apple.CrashReporter 2>/dev/null || true
    echo "::endgroup::"
fi
vt crash 0 crash ios
expect_out "crash ios ukáže pád" "Pád"
vt crash-json 0 crash ios --json
expect_json "crash --json má bundle ID" ".bundle_id == \"$BUNDLE\""
expect_json "crash --json má rámce" '.crashes[0].frames | length > 3'
expect_json "crash --json označí vlastní rámce" '.crashes[0].frames | map(select(.own)) | length >= 1'
if $kmp; then
    expect_json "crash --json najde Kotlin rámec (kfun:)" '.crashes[0].frames | map(select(.symbol | contains("kfun:"))) | length >= 1'
fi
ls -la ~/Library/Logs/DiagnosticReports | tail -5 || true
# Co report obsahuje o důvodu pádu (fatalError zpráva, termination).
IPS=$(ls -t ~/Library/Logs/DiagnosticReports/*.ips 2>/dev/null | head -1)
if [[ -n $IPS ]]; then
    echo "::group::Obsah $IPS (asi, exception, termination)"
    tail -n +2 "$IPS" | jq '{asi, exception, termination, crashReporterKey: null}' || true
    echo "::endgroup::"
fi

# --- Vypnutý simulátor: --device ho nastartuje ---
if [[ -n $SIM2 && $SIM2 != "$SIM1" ]]; then
    xcrun simctl shutdown "$SIM2" || true
    vt run-cold 0 run ios --device "$SIM2" --no-check
    if wait_for 60 app_running "$SIM2"; then ok "run --device nastartoval $SIM2_NAME a spustil aplikaci"; else bad "run --device: aplikace na $SIM2_NAME neběží"; fi
    vt_bg logs-device 40 logs ios --device "$SIM2_NAME"
    expect_out "logs --device čte vybraný simulátor" "VITALS_E2E_TICK"
    xcrun simctl shutdown "$SIM2" || true
fi

vt run-release 0 run ios --release --simulator "$SIM1" --no-check
expect_out "run --release použije Release" "Release"
if [[ -d .vitals/ios-build/Build/Products/Release-iphonesimulator ]]; then ok "release build je v Release-iphonesimulator"; else bad "chybí .vitals/ios-build/Build/Products/Release-iphonesimulator"; fi
vt run-configuration 0 run ios --configuration Debug --simulator "$SIM1" --no-check

# --- Testy a build ---
if $kmp; then
    vt test 0 test
    vt test-ios 0 test ios
    expect_out "test ios spustí testy na simulátoru" "iosSimulatorArm64Test|test"
    vt build-profile 0 build --profile --top 5
else
    vt test 0 test
    expect_out "test ukáže počet testů" "2"
    expect_no_out "test nenahlásí 0 testů" "0 test"
    vt build-profile 2 build --profile
    expect_out "build --profile v iOS projektu vysvětlí proč ne" "Gradle"
fi
vt build 0 build

# --- Lint ---
if command -v swiftlint >/dev/null; then
    vt lint-ios any lint ios
    expect_out "lint ios spustí SwiftLint" "SwiftLint|swiftlint"
    expect_no_out "lint ios nespadne" "panicked"
    vt lint-ios-json any lint ios --json
    expect_json "lint ios --json je platný JSON" 'type == "object" or type == "array"'
fi

# --- CI, úklid, cache ---
vt ci 0 ci --print
expect_out "ci --print má macOS job pro iOS" "macos|macOS|saas-macos"
vt deps any deps
expect_no_out "deps nespadne" "panicked"
vt clean-list 0 clean
vt clean-dd 0 clean derived-data --yes
if [[ ! -d .vitals/ios-build ]]; then ok "clean derived-data smazal .vitals/ios-build"; else bad "clean derived-data nechal .vitals/ios-build"; fi
vt cache 0 cache
vt cache-json 0 cache --json
expect_json "cache --json je platný JSON" 'type == "object" or type == "array"'

xcrun simctl shutdown all || true
finish
