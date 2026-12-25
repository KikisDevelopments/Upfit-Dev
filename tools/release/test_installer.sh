#!/usr/bin/env bash
# Install, run and remove the installer without a window, and check every step.
#
#   bash tools/release/test_installer.sh out/release/<version>/upfit-<version>-setup.exe [model.z3d]
#
# Installs into a new folder under target/dist-work/. For a minute the Start menu has the Upfit entries.
# Refuses to run when Upfit is installed on this PC, because it would replace that installation.
# The settings folder of the user is not touched: UPFIT_CONFIG_DIR points into the test folder.
set -uo pipefail
cd "$(dirname "$0")/../.."
setup="$(cygpath -aw "$1")"
model="${2:-}"
[ -z "$model" ] || model="$(cygpath -am "$model")"
key='HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B0E3A53-2F0B-4C57-9E3C-0D6C0B1B7A21}_is1'
menu="$APPDATA/Microsoft/Windows/Start Menu/Programs/Upfit"
export MSYS2_ARG_CONV_EXCL='*' MSYS_NO_PATHCONV=1
has_key() { reg.exe query "$key" > /dev/null 2>&1; }
has_open_with() { reg.exe query 'HKCU\Software\Classes\Upfit.Model' > /dev/null 2>&1; }
if has_key || [ -d "$menu" ]; then
    echo "test_installer: Upfit is installed on this PC. Not touched."
    exit 2
fi
run="target/dist-work/install-test-$(date +%Y%m%d_%H%M%S)"
mkdir -p "$run/cfg/workspaces" "$run/cfg/parked"
cfg="$run/cfg"
export UPFIT_CONFIG_DIR="$(cygpath -aw "$cfg")" UPFIT_ADDONS_DIR="$(cygpath -aw "$run/addons")"
fails=0
check() { if "${@:2}"; then echo "PASS $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }
no() { ! "$@"; }
gone() { for _ in $(seq 40); do [ -e "$1" ] || return 0; sleep 0.5; done; return 1; }

round() { # name, install switches, uninstall switches
    local app="$run/$1/Upfit"
    echo "== $1"
    "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/DIR=$(cygpath -aw "$app")" "/LOG=$(cygpath -aw "$run/$1-setup.log")" $2
    check "setup ends with code 0" [ $? = 0 ]
    for f in upfit.exe upfit-cli.exe README.txt LICENSE.txt THIRD-PARTY-LICENSES.txt unins000.exe; do check "installed: $f" [ -f "$app/$f" ]; done
    check "Start menu entry" [ -f "$menu/Upfit.lnk" ]
    check "entry in Windows Settings > Apps" has_key
    check "no administrator was needed" grep -q "User privileges: None\|Administrative install mode: No" "$run/$1-setup.log"
    if [ -n "${UPFIT_SIGN:-}" ]; then
        powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools/release/sign.ps1 -Verify "$(cygpath -aw "$app/unins000.exe")" "$(cygpath -aw "$app/upfit.exe")" "$(cygpath -aw "$app/upfit-cli.exe")"
        check "signature of the uninstaller and the programs" [ $? = 0 ]
    fi
    ls "$menu"
    "$app/upfit-cli.exe" --version
    check "upfit-cli --version" [ $? = 0 ]
    ( cd "$app" && timeout 170 ./upfit.exe --size 1280x800 ${model:+--open "$model"} --addon-root "$UPFIT_ADDONS_DIR" --ui-script "wait:4;wsdump" \
        --window-shot "$(cygpath -aw "../../$1.png")" --log "$(cygpath -aw "../../$1.txt")" > /dev/null 2>&1 )
    check "the installed app starts, runs a script and ends with code 0" [ $? = 0 ]
    check "the script ran" grep -q "ui-script: wsdump" "$run/$1.txt"
    if [ "$1" = second ]; then check "'Open with' entries" has_open_with; else check "no file type entries by default" no has_open_with; fi
    "$app/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART $3
    check "uninstall removes the program folder" gone "$app"
    check "uninstall removes the Start menu entries" gone "$menu"
    check "uninstall removes the entry in Windows Settings" no has_key
    check "uninstall removes the file type entries" no has_open_with
}

echo '{}' > "$cfg/test_settings.json"; echo x > "$cfg/workspaces/a.json"; echo x > "$cfg/parked/keep.txt"
round first "" ""
check "settings stay" [ -f "$cfg/test_settings.json" ]
check "saved workspaces stay" [ -f "$cfg/workspaces/a.json" ]
round second "/TASKS=openwith" "/REMOVESETTINGS=1"
check "/REMOVESETTINGS=1 removes settings" gone "$cfg/test_settings.json"
check "/REMOVESETTINGS=1 removes workspaces" gone "$cfg/workspaces"
check "parked game files stay" [ -f "$cfg/parked/keep.txt" ]
echo "failed: $fails (folder: $run)"
[ "$fails" = 0 ]
