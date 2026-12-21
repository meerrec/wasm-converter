#!/usr/bin/env python3
"""Регрессии проверки Office reference artifacts."""

import hashlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest

from PIL import Image

SPEC = importlib.util.spec_from_file_location("validate_references", Path(__file__).with_name("validate_references.py"))
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class ReferenceValidationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        buffer = io.BytesIO()
        Image.new("RGBA", (2, 3), (10, 20, 30, 255)).save(buffer, format="PNG")
        self.data = buffer.getvalue()
        self.path = self.root / "page.png"
        self.path.write_bytes(self.data)
        self.metadata = {
            "sha256": hashlib.sha256(self.data).hexdigest(),
            "width": 2,
            "height": 3,
            "bytes": len(self.data),
            "colorType": "RGBA8",
        }

    def tearDown(self):
        self.temp.cleanup()

    def test_real_png_passes(self):
        self.assertEqual(MODULE.validate_png(self.path, self.metadata, "fixture"), [])

    def test_lfs_pointer_is_not_accepted_as_png(self):
        self.path.write_bytes(MODULE.LFS_POINTER + b"\noid sha256:" + b"0" * 64 + b"\nsize 123\n")
        errors = MODULE.validate_png(self.path, self.metadata, "fixture")
        self.assertTrue(any("Git LFS pointer instead of PNG" in error for error in errors))
        self.assertTrue(any("invalid PNG" in error for error in errors))

    def test_digest_size_dimensions_and_format_are_checked(self):
        cases = ("sha256", "bytes", "width", "height")
        for key in cases:
            with self.subTest(key=key):
                metadata = dict(self.metadata)
                metadata[key] = "0" * 64 if key == "sha256" else metadata[key] + 1
                self.assertTrue(MODULE.validate_png(self.path, metadata, "fixture"))
        jpeg = self.root / "page.jpg"
        Image.new("RGB", (2, 3)).save(jpeg, format="JPEG")
        metadata = dict(self.metadata)
        metadata.update(bytes=jpeg.stat().st_size, sha256=hashlib.sha256(jpeg.read_bytes()).hexdigest())
        errors = MODULE.validate_png(jpeg, metadata, "fixture")
        self.assertTrue(any("expected PNG" in error for error in errors))

    def test_repeatability_must_match_current_capture_digest(self):
        digest = self.metadata["sha256"]
        report = {
            "repeatable": True,
            "summary": dict(MODULE.EXPECTED_COUNTS),
            "results": [{"id": "capture-1", "firstSha256": digest, "secondSha256": digest}],
            "pdfs": [],
        }
        self.assertEqual(MODULE.validate_repeatability(report, {"capture-1": digest}, {}), [])
        report["results"][0]["firstSha256"] = "0" * 64
        errors = MODULE.validate_repeatability(report, {"capture-1": digest}, {})
        self.assertTrue(any("not bound to current capture" in error for error in errors))


if __name__ == "__main__":
    unittest.main()
