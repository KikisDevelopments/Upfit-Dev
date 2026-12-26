#!/usr/bin/env bash
# From a commit to the download files in out/release/<version>/. Nothing is uploaded.
#
#   bash tools/release/make_release.sh             from HEAD, not from uncommitted files
#   bash tools/release/make_release.sh <commit>
#   bash tools/release/make_release.sh --here      from this folder as it is
#   bash tools/release/make_release.sh --built <folder>   as --here, but upfit.exe and upfit-cli.exe are in <folder>
#                                                  already. Compiles nothing (GitHub Actions)
#
# OUT=<new folder>     instead of out/release/<version>
# UPFIT_SIGN=<route>   sign, see sign.ps1. Without it the files are not signed.
set -euo pipefail
cd "$(dirname "$0")/../.."
repo="$PWD"
arg="${1:-HEAD}"
export UPFIT_DIST_DIR="${UPFIT_DIST_DIR:-$(cygpath -am target/dist)}"

exes=
if [ "$arg" = --built ]; then
    [ -n "${2:-}" ] || { echo "make_release.sh: --built needs the folder of the programs" >&2; exit 2; }
    exes="$(cygpath -am "$2")"
    arg=--here
fi

if [ "$arg" != --here ]; then
    sha="$(git rev-parse --verify "$arg^{commit}")"
    src="$repo/target/dist-work/src-${sha:0:12}"
    if [ ! -d "$src" ]; then
        mkdir -p "$src"
        git archive "$sha" | tar x -C "$src"
    fi
else
    sha="$(git rev-parse HEAD)"
    src="$repo"
fi
UPFIT_SAMPLES="$(cygpath -am samples)"
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct "$sha")"
export UPFIT_SAMPLES SOURCE_DATE_EPOCH
[ "$arg" = --here ] || export UPFIT_GIT_SHA="$sha"
[ -n "${ISCC:-}" ] || ISCC="$(bash tools/release/get_inno.sh)"
export ISCC

cd "$src"
version="$("${PYTHON:-python}" -c "import sys; sys.path.insert(0, 'tools/release'); import check_exe; print(check_exe.release_version())" | tr -d '\r')"
out="${OUT:-$repo/out/release/$version}"
echo "Upfit $version from commit $sha"
if [ -z "$exes" ]; then
    "${PYTHON:-python}" tools/release/third_party_licenses.py --check
    bash tools/build_dist.sh
    exes="$UPFIT_DIST_DIR/dist"
fi
# Words that must not be in a program that is given away. The list is not published, so a public clone has none.
if [ -f scripts/public/scan_exe.py ]; then
    "${PYTHON:-python}" scripts/public/scan_exe.py "$exes/upfit.exe" "$exes/upfit-cli.exe"
else
    echo "no word list in this folder: the programs were not searched"
fi
"${PYTHON:-python}" tools/release/package.py --exe-dir "$exes" --out "$(cygpath -am "$out")"
echo "built from commit $sha" > "$out/BUILD.txt"
