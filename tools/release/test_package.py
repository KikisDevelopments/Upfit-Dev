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

# release -> number of the files. The same table is in apps/upfit-app/resources/numeric.rs.
NUMERIC = {
    "0.1.0-beta.1": "0.1.0.10",
    "0.1.0-beta.1.1": "0.1.0.11",
    "0.1.0-beta.1.9": "0.1.0.19",
    "0.1.0-beta.2": "0.1.0.20",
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
    "0.1.0-beta.1": "0.1.0 beta",
    "0.1.0-beta.1.1": "0.1.0 beta 1.1",
    "0.1.0-beta.1.2": "0.1.0 beta 1.2",
    "0.1.0-beta.2": "0.1.0 beta 2",
    "0.1.0-beta.2.1": "0.1.0 beta 2.1",
    "0.1.0-beta.10": "0.1.0 beta 10",
    "0.1.0": "0.1.0",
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


if __name__ == "__main__":
    unittest.main()
