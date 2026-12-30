#!/usr/bin/env python3
"""Check programs before they are given to other people. Exit code 1 when something is wrong.

  python tools/release/check_exe.py upfit.exe upfit-cli.exe
  python tools/release/check_exe.py --count-only old.exe     (table only, always exit code 0)

- How often the build PC's user name, a C:\\Users path and the repository and build paths are in it (8 and 16 bit text).
- DLLs a clean Windows does not have (Visual C++ runtime).
- Version information with the release from Cargo.toml.
- The test feed of the update check (feature update-test-feed), which lets the environment choose the address.
"""
import getpass
import os
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def release_version():
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^\[workspace\.metadata\.upfit\]\n(?:[^\[\n].*\n)*?release = "([^"]+)"', text, re.M)
    if not m:
        sys.exit('Cargo.toml: release = "..." under [workspace.metadata.upfit] is missing')
    return m.group(1)


def private_patterns():
    """name -> regex over bytes, slashes in both directions, any case"""
    user = Path.home().name

    def path(p):
        return rb"[\\/]+".join(re.escape(x.encode()) for x in re.split(r"[\\/]+", str(p)) if x)

    build = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    if build.is_relative_to(Path.home()):  # the home folder can be replaced and the rest still be there
        build = build.relative_to(Path.home())
    names = {re.escape(n.encode()) for n in (user, getpass.getuser())}
    return {
        "user name": rb"(?<![A-Za-z0-9])(?:" + b"|".join(sorted(names)) + rb")(?![A-Za-z0-9])",
        "C:\\Users": rb"[A-Z]:[\\/]+Users[\\/]",
        "repo path": path(ROOT),
        "build path": path(build),
    }


def count(data, rx):
    wide = data.replace(b"\0", b"")  # UTF-16 text without its zero bytes
    return max(len(re.findall(rx, data, re.I)), len(re.findall(rx, wide, re.I)))


def imports(data):
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    nsec, optsize = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    secs = [struct.unpack_from("<IIII", data, opt + optsize + 40 * i + 8) for i in range(nsec)]

    def off(rva):
        return next((rva - va + raw for vs, va, rs, raw in secs if va <= rva < va + max(vs, rs)), None)

    out = []
    for slot, step, field in ((1, 20, 12), (13, 32, 4)):  # imports, delay imports
        rva = struct.unpack_from("<I", data, opt + 112 + 8 * slot)[0]
        at = off(rva) if rva else None
        while at is not None:
            name = struct.unpack_from("<I", data, at + field)[0]
            if not name:
                break
            o = off(name)
            out.append(data[o : data.index(b"\0", o)].decode())
            at += step
    return out


def main():
    args = sys.argv[1:]
    only = "--count-only" in args
    want, bad = release_version(), []
    pats = private_patterns()
    print(f"{'file':<16}{'bytes':>12}" + "".join(f"{k:>12}" for k in pats))
    for f in [Path(a) for a in args if not a.startswith("--")]:
        data = f.read_bytes()
        n = {k: count(data, rx) for k, rx in pats.items()}
        print(f"{f.name:<16}{len(data):>12,}" + "".join(f"{v:>12,}" for v in n.values()))
        bad += [f"{f.name}: {k} is in it {v} time(s)" for k, v in n.items() if v]
        if count(data, rb"UPFIT_TEST_FEED"):
            bad.append(f"{f.name}: built with the test feed of the update check. Never give this program away")
        if count(data, rb"UPFIT_TEST_RPF_KEY"):
            bad.append(f"{f.name}: built with the test key for encrypted packs. Never give this program away")
        if data[:2] == b"MZ":
            dlls = [d for d in imports(data) if re.match(r"(vcruntime|msvcp|concrt|ucrtbase$|ucrtbased|api-ms-win-crt)", d, re.I)]
            bad += [f"{f.name}: needs {d}, which a clean Windows may not have" for d in dlls]
            if f'ProductVersion\0\0{want}\0'.encode("utf-16-le") not in data and f'ProductVersion\0{want}\0'.encode("utf-16-le") not in data:
                bad.append(f"{f.name}: no version information for {want}. Is the Windows SDK (rc.exe) installed?")
    for b in bad:
        print("  " + b)
    if bad and not only:
        sys.exit(1)


if __name__ == "__main__":
    main()
