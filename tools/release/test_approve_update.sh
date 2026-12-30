#!/usr/bin/env bash
# Tests of approve_update.sh with keys that are made for the test and thrown away. No real key is needed or looked for.
#
#   bash tools/release/test_approve_update.sh <folder with approve_update.exe and update_manifest.exe>
#
# The tool has to be built with the features approve,test-feed, so that it takes the public halves from the environment
# (scripts/ui/build_update_219.sh does it). The last check uses the real one and its built-in keys: REAL=<approve_update.exe>.
set -uo pipefail
cd "$(dirname "$0")/../.."
B="$(cygpath -am "$1")"
W="$(mktemp -d "${TMPDIR:-.}/approve_XXXXXX")"; W="$(cygpath -am "$W")"
fails=0
check() { if grep -Eq -- "$3" <<< "$2"; then echo "PASS $1"; else echo "FAIL $1 (want $3; $2)"; fails=$((fails + 1)); fi; }
absent() { if [ -n "$2" ] && ! grep -Eq -- "$3" <<< "$2"; then echo "PASS $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }
public() { sed -n 's/.*UPFIT_UPDATE_PUBLIC: //p' "$1" | tr -d '\r'; }
approve() { OUT="$(bash tools/release/approve_update.sh "$@" 2>&1; echo "exit $?")"; }
signed() { [ -e "$W/f/upfit-update.json.install.sig" ] && echo written || echo nothing; }
V=0.1.0-beta.92
for k in release install other; do "$B/update_manifest.exe" new-key "$W/$k.key" > "$W/$k.txt"; done
mkdir "$W/f"
echo "an installer" > "$W/f/upfit-$V-setup.exe"; echo "a zip" > "$W/f/upfit-$V-windows-x64.zip"; echo "- News" > "$W/notes.md"
UPFIT_UPDATE_KEY="$(cat "$W/release.key")" "$B/update_manifest.exe" make --page-prefix https://updates.example/releases/ --version $V --files "$W/f" --notes "$W/notes.md" --out "$W/f" > /dev/null
export UPFIT_APPROVE_TOOL="$B/approve_update.exe" UPFIT_TEST_FEED=http://127.0.0.1:9/feed/ UPFIT_TEST_FEED_PUBLISHER=unchecked
export UPFIT_TEST_FEED_KEY="$(public "$W/release.txt")" UPFIT_TEST_FEED_INSTALL_KEY="$(public "$W/install.txt")"
unset UPFIT_INSTALL_KEY_FILE

approve "$W/f" $V
check "without a key file it says what to set" "$OUT" 'UPFIT_INSTALL_KEY_FILE is not set.*'
check "... and ends with an error" "$OUT $(signed)" 'exit 1 nothing'
OUT="$("$B/approve_update.exe" "$W/f" $V 2>&1; echo "exit $?")"
check "the tool alone says it too" "$OUT" 'UPFIT_INSTALL_KEY_FILE is not set'
approve check "$W/f"
check "no approval yet" "$OUT" 'there is no upfit-update.json.install.sig: not approved'
export UPFIT_INSTALL_KEY_FILE="$W/install.key"
approve "$W/f" 9.9.9
check "a version that is not announced" "$OUT" '9.9.9 is not in upfit-update.json'
check "... nothing is written" "$OUT $(signed)" 'exit 1 nothing'
for k in release other; do
    UPFIT_INSTALL_KEY_FILE="$W/$k.key" approve "$W/f" $V
    check "the $k key is no install key" "$OUT $(signed)" 'not one of the install keys'
    check "... nothing is written" "$OUT $(signed)" 'exit 1 nothing'
done
UPFIT_TEST_FEED_PUBLISHER=1.2.3 approve "$W/f" $V
check "an installer without Upfit's code signature" "$OUT $(signed)" 'no valid code signature'
cp "$W/f/upfit-$V-setup.exe" "$W/keep"; echo "an installex" > "$W/f/upfit-$V-setup.exe"
approve "$W/f" $V
check "another installer than the announced one" "$OUT $(signed)" 'size or SHA-256 is not the one'
cp "$W/keep" "$W/f/upfit-$V-setup.exe"
approve "$W/f" $V
check "the right files" "$OUT $(signed)" 'APPROVED: .*'
check "... are shown: version, names, size, SHA-256" "$(tr '\n' ' ' <<< "$OUT")" "Version $V .*upfit-$V-setup.exe.*13 bytes, SHA-256 $(sha256sum < "$W/keep" | cut -c1-64).*windows-x64.zip"
check "... exit code 0" "$OUT $(signed)" 'exit 0 written'
absent "... nothing of the key" "$OUT" "$(cut -c1-12 "$W/install.key")"
unset UPFIT_INSTALL_KEY_FILE
approve check "$W/f/upfit-update.json"
check "check: good, without a key" "$OUT" 'signed by install key 1 of 1'
echo " " >> "$W/f/upfit-update.json"
approve check "$W/f"
check "check: a manifest that was changed afterwards" "$OUT" 'not signed by a release key'
if [ -n "${REAL:-}" ]; then
    sed -i '$ d' "$W/f/upfit-update.json"
    unset UPFIT_TEST_FEED UPFIT_TEST_FEED_KEY UPFIT_TEST_FEED_INSTALL_KEY UPFIT_TEST_FEED_PUBLISHER
    UPFIT_APPROVE_TOOL="$REAL" UPFIT_INSTALL_KEY_FILE="$W/install.key" approve "$W/f" $V
    check "the real tool trusts only the real release key" "$OUT" 'not signed by a release key'
fi
echo "failed: $fails (folder: $W)"
[ "$fails" = 0 ]
