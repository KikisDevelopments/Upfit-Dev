#!/usr/bin/env python3
"""Make the download files from built programs: portable zip, installer, checksums, release notes.

  python tools/release/package.py --exe-dir target/dist/dist [--out out/release/<version>] [--no-installer]
  python tools/release/package.py --notes            only print the release notes of this version

The order matters: the programs are signed first (sign.ps1, skipped without a certificate), then go into
the zip and the installer, the installer is signed while it is built, and the checksums come last.
"""
import argparse
import datetime
import hashlib
import os
import platform
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_exe  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
RELEASE = check_exe.release_version()
SIGN = ROOT / "tools/release/sign.ps1"
SIGNED = bool(os.environ.get("UPFIT_SIGN"))
# file in the package -> file in the repository
DOCS = {
    "LICENSE.txt": "LICENSE",
    "LICENSING.md": "LICENSING.md",
    "LICENSES/MIT.txt": "LICENSES/MIT.txt",
    "ATTRIBUTION.md": "ATTRIBUTION.md",
    "THIRD-PARTY-LICENSES.txt": "tools/release/THIRD-PARTY-LICENSES.txt",
}


def display(release):
    """0.1.0-beta.2 -> Beta 2, 0.1.0-beta.2.1 -> Beta 2.1, 1.0.0 -> 1.0.0, 1.1.0-beta.1 -> 1.1.0 Beta 1.

    Only for texts; tags and file names keep the number. The same rule as friendly() in crates/upfit-update/src/name.rs.
    """
    m = re.fullmatch(r"([0-9]+\.[0-9]+\.[0-9]+)-beta\.([1-9][0-9]*(?:\.(?:0|[1-9][0-9]*))?)", release)
    if not m:
        return release
    return f"Beta {m[2]}" if m[1] == "0.1.0" else f"{m[1]} Beta {m[2]}"


def numeric(release):
    """The four numbers Windows wants. The same rule as in apps/upfit-app/resources/numeric.rs.

    beta.N -> N * 10, beta.N.M -> N * 10 + M, no label -> 1000. Not simply the last number: 0.1.0-beta.1 was shipped as
    0.1.0.1, and 0.1.0-beta.1.1 would get the same. Now every later version is above it.
    """
    num = r"(0|[1-9][0-9]*)"
    m = re.fullmatch(rf"{num}\.{num}\.{num}(?:-[a-z]+\.([1-9][0-9]?)(?:\.([0-9]))?)?", release)
    if not m or any(int(x) > 0xFFFF for x in m.groups()[:3]):
        sys.exit(f"version {release}: Windows cannot number it. Allowed: 1.2.3, 1.2.3-beta.N and 1.2.3-beta.N.M with N 1 to 99 and M 0 to 9")
    n = int(m[4]) * 10 + int(m[5] or 0) if m[4] else 1000
    return f"{m[1]}.{m[2]}.{m[3]}.{n}"


UNSIGNED = """This build is not code-signed yet.
- Windows SmartScreen will warn: "Windows protected your PC". Click "More info", then "Run anyway".
- Some Windows 11 PCs have Smart App Control, which may block Upfit and has no "Run anyway". If yours does,
  please wait for a signed build.
- Only use a file from the official download page, and compare its SHA-256 with SHA256SUMS.txt there.
  In PowerShell:  Get-FileHash .\\{file} -Algorithm SHA256
"""


def readme(zip_name):
    text = f"""Upfit {display(RELEASE)}
{"=" * (6 + len(display(RELEASE)))}

An editor for GTA V emergency vehicles (LSPDFR and FiveM), and a command line tool. Windows 10 or 11, 64-bit.

{"This is a beta. Most features have not been tested in the game yet. Keep your original files, and test every" + chr(10) + "export before you share it." + chr(10) + chr(10) if "-" in RELEASE else ""}START
  upfit.exe        the editor
  upfit-cli.exe    the command line tool; upfit-cli --help lists the commands

"""
    if not SIGNED:
        text += "WINDOWS WARNS ABOUT THIS PROGRAM\n" + UNSIGNED.format(file=zip_name) + "\n"
    text += """WHERE THINGS ARE
  Settings, saved workspaces, add-ons:  %LOCALAPPDATA%\\upfit
  Files Upfit moved out of the game:    %LOCALAPPDATA%\\upfit\\parked
  Exports, until you choose a folder:   Documents\\Upfit\\Exports
  Projects:                             where you saved them

REMOVE
  Installer version: Windows Settings > Apps. It asks whether your settings go too.
  Portable version:  delete this folder. For the settings, delete %LOCALAPPDATA%\\upfit as well, but look into
                     "parked" first: it can hold files that belong to your game.

LICENCE
  Upfit is free software under the GNU GPL, version 3 or later: LICENSE.txt, LICENSING.md.
  The source code is on the page this download came from.
  Work of others in it: ATTRIBUTION.md and THIRD-PARTY-LICENSES.txt.
  Upfit is not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.
"""
    return text.replace("\n", "\r\n").encode("utf-8")


def notes():
    """The changelog section of this version, with the notice about unsigned builds in front."""
    text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    m = re.search(rf"^## \[{re.escape(RELEASE)}\][^\n]*\n(.*?)(?=^## \[|\Z)", text, re.M | re.S)
    if not m:
        sys.exit(f"CHANGELOG.md has no section '## [{RELEASE}]'")
    section, head = m.group(1), ""
    if SIGNED:  # the changelog is written before it is known whether this build gets signed
        section = re.sub(r"^- \*\*Not code-signed\*\*.*\n(?:  .*\n)*", "", section, flags=re.M)
    else:
        body = UNSIGNED.format(file=f"upfit-{RELEASE}-setup.exe").split("\n", 1)[1]
        body = re.sub(r"\n  In PowerShell:  (.*)", r"\n  In PowerShell: `\1`", body)
        repo = os.environ.get("GITHUB_REPOSITORY")
        if repo:
            body += f"  With the GitHub command line: `gh attestation verify <file> -R {repo}`\n"
        head = "> [!WARNING]\n> **This build is not code-signed yet.**\n" + "".join(f"> {x}\n".replace("> \n", ">\n") for x in body.rstrip().splitlines()) + "\n"
    return head + section.strip() + "\n"


def private_words():
    """Names that must not be in a package. Taken from this PC, so that they are not in this file."""
    words = {Path.home().name, platform.node()}
    samples = ROOT / "samples"
    repo_samples = Path(os.environ.get("UPFIT_SAMPLES", samples))
    if repo_samples.is_dir():
        words |= {p.stem for p in repo_samples.iterdir() if len(p.stem) >= 4}
    return sorted(w for w in words if w)


def check_private(folder):
    """Nothing of the build PC in the package. Names of samples in a program are only shown."""
    bad = []
    lan = rb"(?<![\d.])(?:192\.168|10\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d{1,3}\.\d{1,3}(?![\d.])"
    rules = {f"name {w!r}": rb"(?<![A-Za-z0-9])" + re.escape(w.encode()) + rb"(?![A-Za-z0-9])" for w in private_words()}
    rules |= {"home path": rb"[A-Z]:[\\/]+Users[\\/]+(?!<|name\b|you\b)\w", "private network address": lan}
    hard = {f"name {w!r}" for w in (Path.home().name, platform.node())} | {"home path", "private network address"}
    for f in sorted(p for p in folder.rglob("*") if p.is_file()):
        data = f.read_bytes()
        for what, rx in rules.items():
            n = check_exe.count(data, rx)
            if n:
                line = f"{f.relative_to(folder).as_posix()}: {what}, {n} time(s)"
                stop = what in hard or f.suffix != ".exe"
                print(("  PRIVATE: " if stop else "  look at: ") + line)
                bad += [line] if stop else []
    if bad:
        sys.exit("package: private data in the package")


def run(cmd):
    sys.stdout.flush()
    r = subprocess.run([str(c) for c in cmd])
    if r.returncode:
        sys.exit(f"package: {Path(str(cmd[0])).name} failed with exit code {r.returncode}")


def powershell(*args):
    run(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", SIGN, *args])


def make_zip(stage, target, stamp):
    """Same content, same bytes: sorted names, the time of the commit, no attributes of the PC."""
    top = target.stem
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in sorted(p for p in stage.rglob("*") if p.is_file()):
            i = zipfile.ZipInfo(f"{top}/{f.relative_to(stage).as_posix()}", stamp)
            i.compress_type, i.external_attr, i.create_system = zipfile.ZIP_DEFLATED, 0, 0
            z.writestr(i, f.read_bytes(), compresslevel=9)


def make_installer(stage, out, app):
    iscc = os.environ.get("ISCC")
    if not iscc or not Path(iscc).is_file():
        sys.exit('package: set ISCC to ISCC.exe of Inno Setup 7: ISCC="$(bash tools/release/get_inno.sh)"')
    has_check = "--check" in re.findall(r"--[a-z-]+", subprocess.run([app, "--help"], capture_output=True, text=True, encoding="utf-8").stdout)
    defs = {"Stage": stage, "Out": out, "Release": RELEASE, "Display": display(RELEASE), "Numeric": numeric(RELEASE), "HaveCheck": int(has_check), "Sign": int(SIGNED)}
    cmd = [iscc, "/Q", *[f"/D{k}={v}" for k, v in defs.items()]]
    if SIGNED:
        # $f is the file, $q a quotation mark
        cmd.append(f"/Supfit=powershell.exe -NoProfile -ExecutionPolicy Bypass -File $q{SIGN}$q $f")
    run([*cmd, ROOT / "installer/upfit.iss"])
    return has_check


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe-dir")
    ap.add_argument("--out", default=str(ROOT / "out/release" / RELEASE))
    ap.add_argument("--no-installer", action="store_true")
    ap.add_argument("--notes", action="store_true")
    ap.add_argument("--time", type=int, help="seconds since 1970 for the files in the zip (time of the commit)")
    a = ap.parse_args()
    numeric(RELEASE)  # stops here, not after the build
    if a.notes:
        sys.stdout.buffer.write(notes().encode("utf-8"))
        return
    if not a.exe_dir:
        ap.error("--exe-dir is missing")
    text = notes()
    out = Path(a.out).resolve()
    if out.exists() and any(out.iterdir()):
        sys.exit(f"package: {out} is not empty. Choose a new folder with --out")
    stage = out / "files"
    stage.mkdir(parents=True)
    exes = []
    for name in ("upfit.exe", "upfit-cli.exe"):
        shutil.copyfile(Path(a.exe_dir) / name, stage / name)
        exes.append(stage / name)
    for to, src in DOCS.items():
        (stage / to).parent.mkdir(exist_ok=True)
        shutil.copyfile(ROOT / src, stage / to)
    zip_file = out / f"upfit-{RELEASE}-windows-x64.zip"
    (stage / "README.txt").write_bytes(readme(zip_file.name))

    run([sys.executable, ROOT / "tools/release/check_exe.py", *exes])
    check_private(stage)
    powershell(*exes)
    powershell("-Verify", *exes)

    seconds = a.time or int(os.environ.get("SOURCE_DATE_EPOCH", "0")) or 1767225600
    for f in stage.rglob("*"):
        if f.is_file():
            os.utime(f, (seconds, seconds))  # the installer keeps file times
    make_zip(stage, zip_file, datetime.datetime.fromtimestamp(seconds, datetime.timezone.utc).timetuple()[:6])
    files = [zip_file]
    if not a.no_installer:
        check = make_installer(stage, out, exes[0])
        setup = out / f"upfit-{RELEASE}-setup.exe"
        powershell("-Verify", setup)
        files.append(setup)
        print(f"installer: Upfit Check entry {'yes' if check else 'no (the app does not know --check)'}")

    sums = {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in files}
    (out / "SHA256SUMS.txt").write_bytes("".join(f"{h} *{n}\n" for n, h in sums.items()).encode())
    (out / "RELEASE-NOTES.md").write_bytes(text.encode("utf-8"))
    base = "<release files url>"
    (out / "site-config.toml").write_bytes(f"""# For [extra.release] in website/src/zola.toml, after the release is published.
# Link the tag, not /releases/latest: GitHub leaves pre-releases out of "latest".
released = true
version = "{display(RELEASE)}"
installer_url = "{base}/v{RELEASE}/upfit-{RELEASE}-setup.exe"
portable_url = "{base}/v{RELEASE}/{zip_file.name}"
notes_url = "<repository url>/releases/tag/v{RELEASE}"
""".encode())
    print(f"\nUpfit {display(RELEASE)} ({RELEASE}), {'signed' if SIGNED else 'NOT signed'}: {out}")
    for f in files:
        print(f"  {sums[f.name]}  {f.stat().st_size:>12,}  {f.name}")


if __name__ == "__main__":
    main()
