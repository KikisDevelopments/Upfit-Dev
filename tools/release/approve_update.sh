#!/usr/bin/env bash
# Approve a published release: allow installed copies of Upfit to install it when their user clicks "Update now". Without
# the approval users only see the notice with the download page.
#
# .github/workflows/update-feed.yml runs this after a release was published, when the install key is on GitHub. By hand it
# is the fallback, on the owner's PC: when the key is not on GitHub, or the workflow cannot do it.
#
#   UPFIT_INSTALL_KEY_FILE=<file with the secret half of the install key> bash tools/release/approve_update.sh <folder> <version>
#   bash tools/release/approve_update.sh check <folder>        is the approval that is there a good one? Needs no key
#
# <folder> holds the PUBLISHED files, downloaded again: upfit-update.json, upfit-update.json.sig and the installer. Shows
# version, names, sizes and SHA-256, checks the release key's signature, the files and Windows' answer about the code
# signature, then writes upfit-update.json.install.sig beside them. This script uploads nothing: by hand, add that file to
# the release `update-feed`. To stop new installations, delete the file from `update-feed`.
# The key is only read from the file. Never give it as an argument. On GitHub its only place is the secret
# UPFIT_INSTALL_KEY of the environment "update-approval".
# UPFIT_APPROVE_TOOL = the built tool. Without it, it is built here.
set -euo pipefail
if [ $# -ne 2 ]; then
    echo "usage: approve_update.sh <folder with the published files> <version>, or approve_update.sh check <folder>" >&2
    exit 2
fi
if [ "$1" != check ] && [ -z "${UPFIT_INSTALL_KEY_FILE:-}" ]; then
    echo "approve_update.sh: UPFIT_INSTALL_KEY_FILE is not set. Set it to the path of the file that holds the secret half of" >&2
    echo "the install key, for example:  UPFIT_INSTALL_KEY_FILE=D:/keys/install.txt bash tools/release/approve_update.sh $1 $2" >&2
    exit 1
fi
path() { cygpath -am "$1" 2>/dev/null || realpath "$1"; }
if [ "$1" = check ]; then set -- check "$(path "$2")"; else set -- "$(path "$1")" "$2"; fi
if [ -n "${UPFIT_INSTALL_KEY_FILE:-}" ]; then
    UPFIT_INSTALL_KEY_FILE="$(path "$UPFIT_INSTALL_KEY_FILE")"
    export UPFIT_INSTALL_KEY_FILE
fi
cd "$(dirname "$0")/../.."
tool="${UPFIT_APPROVE_TOOL:-}"
if [ -z "$tool" ]; then
    # no build script of a library may learn where the key is
    env -u UPFIT_INSTALL_KEY_FILE cargo build --quiet --locked --release -p upfit-update --features approve --example approve_update >&2
    tool="${CARGO_TARGET_DIR:-target}/release/examples/approve_update"
fi
"$tool" "$@"
