#!/usr/bin/env bash
# Build the programs that are given to other people.
#
# A plain `cargo build --release` leaves the folders of the build PC in the program, and with them
# the name of its Windows user. This build replaces them, leaves the line tables out ([profile.dist] in
# Cargo.toml), links the C runtime in (a clean Windows has no vcruntime140.dll) and leaves out the
# link time, so that the same commit gives the same file. It has its own build folder, target/dist.
#
#   tools/build_dist.sh                 upfit-cli and upfit -> target/dist/dist/*.exe
#   tools/build_dist.sh -p upfit-cli    only the command line tool
set -euo pipefail
cd "$(dirname "$0")/.."
win() { cygpath -w "$1" 2>/dev/null || echo "$1"; }
repo="$(win "$PWD")"
cargo_home="$(win "${CARGO_HOME:-$HOME/.cargo}")"
home="$(win "$HOME")"
# UPFIT_DIST_DIR changes the build folder. CARGO_TARGET_DIR does not: it is often set for the normal builds.
export CARGO_TARGET_DIR="${UPFIT_DIST_DIR:-$(cygpath -m "$PWD" 2>/dev/null || echo "$PWD")/target/dist}"
export CARGO_INCREMENTAL=0
[ $# -gt 0 ] || set -- -p upfit-cli -p upfit-app

# About shows the commit, but only when it says what is in the program. make_release.sh passes it in,
# because it builds from an exported copy.
if [ -n "${UPFIT_GIT_SHA:-}" ]; then
    export UPFIT_GIT_SHA
elif [ -z "$(git status --porcelain -- apps crates addons assets Cargo.toml Cargo.lock)" ]; then
    UPFIT_GIT_SHA="$(git rev-parse HEAD)"
    export UPFIT_GIT_SHA
else
    echo "build_dist: there are uncommitted changes, so the program names no commit"
fi

# the last match wins: the most special folder comes last. 0x1f separates flags, so that folders
# with spaces work
sep=$'\x1f'
flags="--remap-path-prefix=$home=home${sep}--remap-path-prefix=$cargo_home=cargo${sep}--remap-path-prefix=$repo=upfit"
# files that build scripts generate: cargo writes this path the way it was given, with / or with \
flags="$flags${sep}--remap-path-prefix=$CARGO_TARGET_DIR=target${sep}--remap-path-prefix=$(win "$CARGO_TARGET_DIR")=target"
case "$(rustc -vV)" in
    *windows-msvc*) flags="$flags${sep}-Ctarget-feature=+crt-static${sep}-Clink-arg=-Brepro" ;;
esac
export CARGO_ENCODED_RUSTFLAGS="$flags"
cargo build --profile dist --locked "$@"

# Nothing of the build PC in it, no DLL a clean Windows lacks, version information there?
found=()
for f in "$CARGO_TARGET_DIR"/dist/upfit.exe "$CARGO_TARGET_DIR"/dist/upfit-cli.exe; do
    [ ! -f "$f" ] || found+=("$f")
done
[ ${#found[@]} -gt 0 ] || exit 0
"${PYTHON:-python}" tools/release/check_exe.py "${found[@]}"
