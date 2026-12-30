#!/usr/bin/env python3
"""Tests of the version numbers and names of a release:  python tools/release/test_package.py"""
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package  # noqa: E402

# DISPLAY: the same names are in crates/upfit-update/src/name.rs.
# release -> number of the files. The same table is in apps/upfit-app/resources/numeric.rs.
NUMERIC = {
    "0.1.0-beta.1": "0.1.0.10",
    "0.1.0-beta.1.1": "0.1.0.11",
    "0.1.0-beta.1.9": "0.1.0.19",
    "0.1.0-beta.2": "0.1.0.20",
    "0.1.0-beta.3": "0.1.0.30",
    "0.1.0-beta.3.1": "0.1.0.31",
    "0.1.0-beta.10.3": "0.1.0.103",
    "0.1.0-rc.99.9": "0.1.0.999",
    "0.1.0": "0.1.0.1000",
    "0.1.1-beta.1": "0.1.1.10",
    "1.20.300": "1.20.300.1000",
}
BAD = [
    "", "0.1", "0.1.0.1", "0.1.x", "0.1.65536", "0.01.0", "0.1.0-", "0.1.0-beta", "0.1.0-beta.0", "0.1.0-beta.100", "0.1.0-beta.x", "0.1.0-beta.01", "0.1.0-beta.1.10",
    "0.1.0-beta.1.x", "0.1.0-beta.1.", "0.1.0-beta.1.1.1", "0.1.0-1.1", "0.1.0-beta.+1",
]
DISPLAY = {
    "0.1.0-beta.1": "Beta 1",
    "0.1.0-beta.1.1": "Beta 1.1",
    "0.1.0-beta.1.2": "Beta 1.2",
    "0.1.0-beta.2": "Beta 2",
    "0.1.0-beta.2.1": "Beta 2.1",
    "0.1.0-beta.3.1": "Beta 3.1",
    "0.1.0-beta.10": "Beta 10",
    "0.1.0": "0.1.0",
    "1.0.0": "1.0.0",
    "1.0.1": "1.0.1",
    "1.1.0-beta.1": "1.1.0 Beta 1",
    # not understood: unchanged
    **{r: r for r in ("0.1.0-beta", "0.1.0-beta.0", "0.1.0-beta.01", "0.1.0-beta.x", "0.1.0-beta.1.1.1", "0.1.0-rc.1", "x")},
}


class Versions(unittest.TestCase):
    def test_numeric(self):
        self.assertEqual({r: package.numeric(r) for r in NUMERIC}, NUMERIC)
        order = [tuple(map(int, n.split("."))) for n in NUMERIC.values()]
        self.assertEqual(order, sorted(set(order)))
        self.assertGreater(order[0], (0, 1, 0, 1), "0.1.0-beta.1 was shipped as 0.1.0.1")

    def test_another_shape_stops_the_build(self):
        for release in [*BAD, "0.1.0-beta.1\n", "0.1.0-beta.\u0661"]:
            with self.subTest(release), self.assertRaisesRegex(SystemExit, "Allowed: "):
                package.numeric(release)

    def test_display(self):
        self.assertEqual({r: package.display(r) for r in DISPLAY}, DISPLAY)

    def test_release_page_title(self):
        """The job that makes the draft has no copy of the repository, so it has the rule a second time, for sed."""
        workflow = (package.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        rule = re.search(r"title=\"\$\(sed -E '([^']+)' <<< \"\$TAG\"\)\"", workflow).group(1)
        if not shutil.which("sed"):
            self.skipTest("no sed here")
        out = subprocess.run(["sed", "-E", rule], input="".join(f"v{r}\n" for r in DISPLAY).encode(), capture_output=True, check=True).stdout
        self.assertEqual(out.decode().split("\n")[:-1], list(DISPLAY.values()))

    def test_this_release_has_a_number_and_notes(self):
        package.numeric(package.RELEASE)
        self.assertIn("- ", package.notes())

    def test_changelog_headings_have_the_name(self):
        """From beta 2 on: "## [0.1.0-beta.2] Upfit Beta 2"."""
        text = (package.ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        for release, rest in re.findall(r"^## \[(\d[^\]]*)\](.*)$", text, re.M):
            if release != "0.1.0-beta.1" and not release.startswith("0.1.0-beta.1."):
                with self.subTest(release):
                    self.assertRegex(rest, rf"^ Upfit {re.escape(package.display(release))}(?![\w.])")


if __name__ == "__main__":
    unittest.main()
