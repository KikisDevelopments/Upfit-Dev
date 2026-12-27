#!/usr/bin/env python3
"""Tests of the checks before the update feed is replaced:  python tools/release/test_update_feed.py"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import update_feed  # noqa: E402

# Lowest first. The first list is the one of `versions_are_ordered_with_their_labels` in crates/upfit-update/src/manifest.rs,
# the second is the example of semver.org, section 11.
UPFIT = [
    "0.0.9", "0.1.0-alpha.9", "0.1.0-beta.1", "0.1.0-beta.1.1", "0.1.0-beta.1.2", "0.1.0-beta.2", "0.1.0-beta.10", "0.1.0-rc.1", "0.1.0",
    "0.1.1-beta.1", "0.1.1", "0.2.0", "0.10.0", "1.0.0",
]
SEMVER = ["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0"]
BAD = ["", "0.1", "v0.1.0", "0.1.0.1", "01.1.0", "0.1.0-", "0.1.0-beta.", "0.1.0-beta.01", "0.1.0+build", "0.1.0\n", "0.1.\u0661", None, 1]


def manifest(*versions):
    return json.dumps({"format": 1, "releases": [{"version": v} for v in versions]})


class Order(unittest.TestCase):
    def test_every_pair(self):
        for versions in UPFIT, SEMVER:
            for i, a in enumerate(versions):
                for k, b in enumerate(versions):
                    with self.subTest(a=a, b=b):
                        self.assertEqual(update_feed.order(a) < update_feed.order(b), i < k)
                        self.assertEqual(update_feed.order(a) == update_feed.order(b), i == k)

    def test_not_a_version(self):
        for bad in BAD:
            with self.subTest(bad), self.assertRaises(ValueError):
                update_feed.order(bad)

    def test_going_back(self):
        """The cases of `an_old_file_is_noticed` in manifest.rs, and the plain ones."""
        for new, now, back in [
            (["0.1.0-beta.2"], ["0.1.0-beta.1.1"], False),
            (["0.1.0-beta.1.1"], ["0.1.0-beta.1.1"], False),
            (["0.1.0-beta.1"], ["0.1.0-beta.1.1"], True),
            (["0.1.0"], ["0.1.0-beta.9"], False),
            (["0.1.1"], ["0.1.2"], True),
            (["0.1.1", "0.3.0-beta.1"], ["0.1.2", "0.3.0-beta.1"], True),
            (["0.1.2", "0.3.0-beta.1"], ["0.1.2", "0.3.0-beta.2"], True),
            (["0.3.0"], ["0.1.2", "0.3.0-beta.2"], False),
            (["0.1.2"], ["0.1.2", "0.3.0-beta.2"], True),
        ]:
            with self.subTest(new=new, now=now):
                self.assertEqual(update_feed.goes_back(new, now), back)


class Files(unittest.TestCase):
    def check(self, text, signature="0f" * 64, now=None, tag="v0.1.0-beta.2"):
        with tempfile.TemporaryDirectory() as folder:
            new, feed = Path(folder, "new"), Path(folder, "now")
            new.mkdir()
            feed.mkdir()
            (new / update_feed.MANIFEST).write_text(text, encoding="utf-8")
            (new / update_feed.SIGNATURE).write_bytes(signature.encode())
            if now is not None:
                (feed / update_feed.MANIFEST).write_text(now, encoding="utf-8")
            return update_feed.check(tag, new, feed)

    def test_good(self):
        self.assertIsNone(self.check(manifest("0.1.0-beta.2"), now=manifest("0.1.0-beta.1.1")))
        self.assertIsNone(self.check(manifest("0.1.0-beta.2")), "the feed has no json: this run is the repair")

    def test_the_newest_version_has_to_be_the_tag(self):
        self.assertIn("announces 0.1.0-beta.1.1", self.check(manifest("0.1.0-beta.1.1")))
        self.assertIsNone(self.check(manifest("0.0.9", "0.1.0-beta.2")))
        self.assertIn("announces 0.2.0", self.check(manifest("0.2.0", "0.1.0-beta.2")))
        self.assertIn("another release", self.check(manifest("0.1.0-beta.2"), tag="0.1.0-beta.2"))

    def test_damaged_json(self):
        for bad in ["", "{", "null", "[]", "{}", '{"releases": []}', '{"releases": [1]}', '{"releases": 1}', manifest("0.2"), "<html></html>"]:
            with self.subTest(bad):
                self.assertIn("cannot be read", self.check(bad))
                self.assertIn("in the feed cannot be read", self.check(manifest("0.1.0-beta.2"), now=bad))

    def test_signature(self):
        for bad in ["", "0f" * 63, "0f" * 65, "0F" * 64, "0g" * 64, "0f" * 64 + "\n"]:
            with self.subTest(bad):
                self.assertIn("128 hex digits", self.check(manifest("0.1.0-beta.2"), signature=bad))

    def test_never_back(self):
        self.assertIn("never goes back", self.check(manifest("0.1.0-beta.2"), now=manifest("0.1.0-beta.10")))


if __name__ == "__main__":
    unittest.main()
