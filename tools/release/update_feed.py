#!/usr/bin/env python3
"""Checks the update files of a release before they replace those of the feed. Used by .github/workflows/update-feed.yml.

    python3 tools/release/update_feed.py <tag> <folder with the new files> <folder with the json of the feed>

Changes nothing. Exit code 1 and an error for GitHub's log when the files must not go into the feed.
Does not check whether the signature is a good one: Upfit does that.
"""
import json
import re
import sys
from pathlib import Path

MANIFEST = "upfit-update.json"
SIGNATURE = MANIFEST + ".sig"

NUMBER = "(?:0|[1-9][0-9]*)"
LABEL = f"(?:{NUMBER}|[0-9]*[a-zA-Z-][0-9a-zA-Z-]*)"
VERSION = re.compile(rf"({NUMBER})\.({NUMBER})\.({NUMBER})(?:-({LABEL}(?:\.{LABEL})*))?")


def order(version):
    """Sort key with the order of Semantic Versioning, as `cmp_precedence` of the crate `semver`, which Upfit uses:

    1. The three numbers count first, as numbers: 0.10.0 is above 0.9.0.
    2. With the same numbers, a version without a label is above every one with a label: 0.1.0 is above 0.1.0-rc.1.
    3. Labels are compared part by part. Numbers count as numbers (beta.10 is above beta.2), text goes by ASCII, a number is
       below text. If all parts are equal so far, the longer label is above: beta.1.1 is above beta.1.
    """
    match = VERSION.fullmatch(version) if isinstance(version, str) else None
    if not match:
        raise ValueError(f"{version!r} is not a version")
    *numbers, label = match.groups()
    parts = [(0, int(p), "") if p.isdigit() else (1, 0, p) for p in label.split(".")] if label else []
    return [int(n) for n in numbers], not label, parts


def versions(manifest):
    """The versions in a manifest."""
    found = [release["version"] for release in json.loads(manifest)["releases"]]
    if not found:
        raise ValueError("no release in it")
    for version in found:
        order(version)
    return found


def goes_back(new, now):
    """Is one of the versions `now` taken back by `new`? The rule of `is_older_than` in crates/upfit-update/src/manifest.rs:
    each channel (with label: beta, without: stable) counts for itself, and one may end only when the other has gone past it."""
    channel = {"-" in v: v for v in new}
    for old in now:
        same = channel.get("-" in old)
        if order(same) < order(old) if same else all(order(v) <= order(old) for v in new):
            return True
    return False


def check(tag, new, now):
    """What is wrong, or None."""
    try:
        announced = versions((new / MANIFEST).read_bytes())
    except (ValueError, KeyError, TypeError) as e:
        return f"{MANIFEST} of {tag} cannot be read: {e!r}"
    newest = max(announced, key=order)
    if f"v{newest}" != tag:
        return f"{MANIFEST} of {tag} announces {newest}. It belongs to another release"
    if not re.fullmatch(b"[0-9a-f]{128}", (new / SIGNATURE).read_bytes()):
        return f"{SIGNATURE} of {tag} is not a signature: it has to be exactly 128 hex digits"
    if not (now / MANIFEST).exists():
        return None
    try:
        current = versions((now / MANIFEST).read_bytes())
    except (ValueError, KeyError, TypeError) as e:
        return f"{MANIFEST} in the feed cannot be read: {e!r}. Delete it from the release update-feed and run this again"
    if goes_back(announced, current):
        return f"The feed announces {', '.join(current)} and never goes back, but {tag} announces {', '.join(announced)}"
    print(f"In the feed: {', '.join(current)}. New: {', '.join(announced)}.")
    return None


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    wrong = check(sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]))
    if wrong:
        print(f"::error::{wrong}. The feed was not changed.")
        sys.exit(1)
