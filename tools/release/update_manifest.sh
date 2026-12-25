#!/usr/bin/env bash
# Make and sign the two files of the update check for a finished package folder: upfit-update.json and its .sig.
#
#   bash tools/release/update_manifest.sh out/release/<version> [upfit-update.json of the other channel]
#
# UPFIT_UPDATE_KEY = the secret half of the release key (64 hex digits). Nothing is uploaded: the files go to the address in
# FEED (crates/upfit-update/src/lib.rs) after the release was published.
# UPFIT_UPDATE_TOOL = the built tool. Without it, it is built here.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ $# -ge 1 ] || { echo "usage: update_manifest.sh <package folder> [previous manifest]" >&2; exit 2; }
[ -n "${UPFIT_UPDATE_KEY:-}" ] || { echo "update_manifest.sh: UPFIT_UPDATE_KEY is not set" >&2; exit 1; }
tool="${UPFIT_UPDATE_TOOL:-}"
if [ -z "$tool" ]; then
    # no build script of a library may see the key
    env -u UPFIT_UPDATE_KEY cargo build --locked --release -p upfit-update --example update_manifest
    tool="${CARGO_TARGET_DIR:-target}/release/examples/update_manifest"
fi
version="$("${PYTHON:-python}" -c "import sys; sys.path.insert(0, 'tools/release'); import check_exe; print(check_exe.release_version())" | tr -d '\r')"
"$tool" make --version "$version" --files "$1" --notes "$1/RELEASE-NOTES.md" --out "$1" ${2:+--previous "$2"}
