#!/usr/bin/env python3
"""List the licences of everything that is compiled into upfit.exe and upfit-cli.exe.

  python tools/release/third_party_licenses.py            write tools/release/THIRD-PARTY-LICENSES.txt
  python tools/release/third_party_licenses.py --check    only compare: exit code 1 when it is out of date

Reads `cargo tree` and `cargo metadata` for 64-bit Windows and the licence files in the downloaded crates.
Needs no extra tool and, after a build, no network. Exit code 2: a licence that is not known to go
together with GPL-3.0-or-later (list COMPATIBLE).
"""
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).with_name("THIRD-PARTY-LICENSES.txt")
TARGET = "x86_64-pc-windows-msvc"
APPS = ["upfit-app", "upfit-cli"]
# Licences whose code may be combined into a GPL-3.0-or-later program (gnu.org/licenses/license-list.html).
COMPATIBLE = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "0BSD",
    "BSL-1.0", "CC0-1.0", "Unlicense", "Unicode-3.0", "Unicode-DFS-2016", "MPL-2.0", "GPL-3.0-or-later", "WTFPL",
}
# Fonts are data carried along, not code linked in.
FONT_DATA = {"OFL-1.1", "Ubuntu-font-1.0", "LicenseRef-UFL-1.0"}
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|ofl|ufl)([-_. ].*)?$", re.I)
MIT_TEXT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def cargo(*args):
    r = subprocess.run(["cargo", *args], cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if r.returncode:
        sys.exit(r.stderr)
    return r.stdout


def shipped():
    """(name, version) of what ends up in the programs."""
    pkgs = [x for a in APPS for x in ("-p", a)]
    base = ["tree", "--locked", *pkgs, "--target", TARGET, "--prefix", "none", "-f", "{p}"]
    ids = set()
    for line in cargo(*base, "-e", "normal,no-proc-macro").splitlines():
        m = re.match(r"(\S+) v(\S+)", line)
        if m:
            ids.add(m.groups())
    # C and C++ sources that a build script compiles in come as build dependencies called `*-src`
    for line in cargo(*base, "-e", "normal,build").splitlines():
        m = re.match(r"(\S+-src) v(\S+)", line)
        if m:
            ids.add(m.groups())
    return ids


def choices(expr):
    """SPDX expression -> list of sets: each set is one way to satisfy it."""
    tok = re.findall(r"\(|\)|[^\s()]+", expr.replace("/", " OR "))
    pos = 0

    def atom():
        nonlocal pos
        t = tok[pos]
        pos += 1
        if t == "(":
            r = either()
            pos += 1
            return r
        if pos < len(tok) and tok[pos] == "WITH":
            t = f"{t} WITH {tok[pos + 1]}"
            pos += 2
        return [{t}]

    def both():
        nonlocal pos
        r = atom()
        while pos < len(tok) and tok[pos] == "AND":
            pos += 1
            n = atom()
            r = [a | b for a in r for b in n]
        return r

    def either():
        nonlocal pos
        r = both()
        while pos < len(tok) and tok[pos] == "OR":
            pos += 1
            r = r + both()
        return r

    return either()


def main():
    ids = shipped()
    meta = json.loads(cargo("metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET))
    pk = [p for p in meta["packages"] if (p["name"], p["version"]) in ids and p["source"]]
    pk.sort(key=lambda p: (p["name"].lower(), p["version"]))
    bad, fonts, table, texts, no_file = [], [], [], {}, []
    for p in pk:
        label, expr = f"{p['name']} {p['version']}", p["license"] or ""
        if not expr:
            bad.append(f"{label}: Cargo.toml names no licence")
        else:
            ways = choices(expr)
            if not any(w <= COMPATIBLE for w in ways):
                (fonts if any(w <= COMPATIBLE | FONT_DATA for w in ways) else bad).append(f"{label}: {expr}")
        table.append((label, expr or "see text"))
        folder = Path(p["manifest_path"]).parent
        found = [f for f in sorted(folder.rglob("*")) if f.is_file() and LICENCE_FILE.match(f.name) and f.suffix.lower() not in (".rs", ".py", ".json", ".toml")]
        if not found:
            who = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"]) or f"the {p['name']} authors"
            no_file.append((label, expr, who))
        for f in found:
            t = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            texts.setdefault(re.sub(r"\s+", " ", t), [t, []])[1].append(label)

    line = "=" * 100
    out = [
        "Third-party software in Upfit",
        "",
        "upfit.exe and upfit-cli.exe contain the packages below. Upfit itself is under the GNU General Public",
        "License, version 3 or later (LICENSE.txt). Made by tools/release/third_party_licenses.py.",
        "",
        "Also in the programs: the Rust standard library (MIT or Apache-2.0, the Rust Project Developers), the C and",
        "C++ runtime of Microsoft Visual C++, and the fonts named in ATTRIBUTION.md.",
        "",
        f"{len(table)} packages",
        "",
    ]
    out += [f"  {a:<44} {b}" for a, b in table]
    if no_file:
        out += ["", line, "These packages come without a licence file. Licence and authors as their Cargo.toml says:", line, ""]
        out += [f"  {a:<44} {e}\n      Copyright (c) {w}" for a, e, w in no_file]
        out += ["", "The MIT licence, for those of them that offer it:", "", MIT_TEXT]
    for t, users in texts.values():
        out += ["", line, "Text for: " + ", ".join(dict.fromkeys(users)), line, "", t]
    text = "\n".join(l.rstrip() for l in "\n".join(out).splitlines()) + "\n"

    old = OUT.read_text(encoding="utf-8") if OUT.exists() else ""
    if "--check" in sys.argv:
        if old != text:
            print(f"{OUT.name} is out of date: run python tools/release/third_party_licenses.py")
            sys.exit(1)
    else:
        OUT.write_bytes(text.encode("utf-8"))
    kinds = {}
    for _, e in table:
        kinds[e] = kinds.get(e, 0) + 1
    print(f"{len(table)} packages, {len(texts)} different texts, {len(no_file)} without a licence file, {len(text) // 1024} KB")
    for e, n in sorted(kinds.items(), key=lambda x: -x[1]):
        print(f"  {n:4} {e}")
    for f in fonts:
        print("  FONTS (data, own licence): " + f)
    for b in bad:
        print("  NOT KNOWN TO FIT GPL-3.0: " + b)
    if bad:
        sys.exit(2)


if __name__ == "__main__":
    main()
