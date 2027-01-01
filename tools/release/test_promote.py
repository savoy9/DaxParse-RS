"""Offline checks for the GitHub Release to PyPI handoff."""

from copy import deepcopy
import hashlib
from pathlib import Path
import unittest
from unittest.mock import patch

from promote import check_release, stage


def digest(data):
    return hashlib.sha256(data).hexdigest()


class PromotionTests(unittest.TestCase):
    def setUp(self):
        self.names = [
            "dax-core-1.2.3.crate",
            "dax_parse-1.2.3-cp39-abi3-macosx_11_0_arm64.whl",
            "dax_parse-1.2.3-cp39-abi3-manylinux_2_28_x86_64.whl",
            "dax_parse-1.2.3-cp39-abi3-win_amd64.whl",
            "daxparse-1.2.3-aarch64-apple-darwin.tar.gz",
            "daxparse-1.2.3-x86_64-pc-windows-msvc.tar.gz",
            "daxparse-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
            "daxparse-wasm-1.2.3.tgz",
        ]
        self.manifest = "".join(f"{digest(n.encode())}  {n}\n" for n in self.names).encode()
        self.approved = digest(self.manifest)
        self.record = {
            "tag_name": "v1.2.3", "draft": False, "prerelease": False, "published_at": "2026-01-01T00:00:00Z",
            "assets": [{"id": i, "name": name, "state": "uploaded", "digest": f"sha256:{digest(name.encode())}"}
                       for i, name in enumerate(self.names)]
                      + [{"id": 9, "name": "SHA256SUMS", "state": "uploaded", "digest": f"sha256:{self.approved}"}],
        }

    def test_only_exact_published_wheels(self):
        self.record["assets"].reverse()
        _, wheels = check_release(self.record, "1.2.3", self.approved)
        self.assertEqual(set(wheels.values()), {Path("dist") / n for n in self.names[1:4]})
        for change in (dict(tag_name="v1.2.4"), dict(draft=True), dict(prerelease=True), dict(published_at=None)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                check_release(self.record | change, "1.2.3", self.approved)

    def test_reject_inventory_and_checksum_changes(self):
        assets = self.record["assets"]
        for changed in [assets[:-1], assets + [assets[1]], assets + [dict(name="dax_parse-1.2.3.tar.gz")]]:
            with self.assertRaises(ValueError):
                check_release(self.record | {"assets": changed}, "1.2.3", self.approved)
        for change in (dict(name="other.whl"), dict(state="new"), dict(digest="sha256:" + "0" * 64)):
            record = deepcopy(self.record)
            record["assets"][1].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                check_release(record, "1.2.3", self.approved)
        with self.assertRaises(ValueError):
            check_release(self.record, "1.2.3", "0" * 64)

    @patch.dict("os.environ", GITHUB_REPOSITORY="savoy9/DaxParse-RS")
    @patch("promote.subprocess.check_output")
    def test_reject_corrupt_download_before_inspection(self, download):
        download.side_effect = [self.manifest, b"corrupt wheel"]
        with patch.object(Path, "mkdir"), self.assertRaisesRegex(ValueError, "Corrupt download: .*whl"):
            stage(self.record, "1.2.3", self.approved)
