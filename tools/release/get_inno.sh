#!/usr/bin/env bash
# Get Inno Setup without installing it: download the pinned version, check its SHA-256 and unpack it in
# portable mode (no administrator, no registry entry, no Start menu). Prints the path of ISCC.exe.
#
#   ISCC="$(bash tools/release/get_inno.sh [folder])"      default folder: target/tools/inno-<version>
set -euo pipefail
cd "$(dirname "$0")/../.."
version=7.1.1
sha=8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0
dir="${1:-target/tools/inno-$version}"
if [ ! -f "$dir/ISCC.exe" ]; then
    mkdir -p "$dir"
    setup="$dir/setup.exe"
    curl -fsSL --retry 3 -o "$setup" "https://github.com/jrsoftware/issrc/releases/download/is-${version//./_}/innosetup-$version-x64.exe"
    echo "$sha *$setup" | sha256sum -c - >&2
    MSYS2_ARG_CONV_EXCL='*' "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /PORTABLE=1 "/DIR=$(cygpath -aw "$dir")" >&2
fi
[ -f "$dir/ISCC.exe" ] || { echo "get_inno: ISCC.exe is not in $dir" >&2; exit 1; }
cygpath -am "$dir/ISCC.exe"
