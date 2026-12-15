import hashlib
from pathlib import Path
import struct
import tempfile
import unittest
import zlib

import audit_artwork as audit


def sample_png():
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    return (audit.PNG + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(5))) + chunk(b"IEND", b""))


class ArtworkAuditTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def test_reviewed_redux_art_matches_bundled_artwork(self):
        for name, digest in (
            ("cmz-redux.png", audit.REDUX_PNG),
            ("cmz-redux-logo.png", audit.REDUX_LOGO_PNG),
            ("cmz-redux-background.png", audit.REDUX_BACKGROUND_PNG),
        ):
            with self.subTest(name=name):
                self.assertEqual(hashlib.sha256((audit.BRAND / name).read_bytes()).hexdigest(), digest)

    def test_rejects_unapproved_png_and_accepts_decoder_signatures(self):
        exe = self.root / "cmlauncher"
        exe.write_bytes(audit.PNG + audit.CACHE + b"\x01" + bytes(72) + audit.JPEG)
        self.assertEqual(audit.check_binary(exe, set()), set())
        exe.write_bytes(b"program" + sample_png() + b"trailer")
        with self.assertRaisesRegex(ValueError, "Unapproved embedded artwork"):
            audit.check_binary(exe, set())

    def test_rejects_missing_reviewed_branding(self):
        (self.root / "steam-helper").mkdir()
        (self.root / "steam-helper/SteamHelper.deps.json").write_text(
            '{"runtimeTarget":{"name":"linux"},"targets":{"linux":{"app":{"runtime":{"SteamHelper.dll":{}}}}}}')
        (self.root / "steam-helper/SteamHelper.dll").write_bytes(b"program")
        (self.root / "steam-helper/SteamHelper").write_bytes(b"program")
        (self.root / "cmlauncher").write_bytes(b"old launcher")
        with self.assertRaisesRegex(ValueError, "missing the reviewed CMLauncher branding"):
            audit.audit(self.root)

    def test_rejects_renamed_launcher_and_unlisted_nested_executable(self):
        (self.root / "cmlauncher-pre-logo-running.exe").write_bytes(b"MZ")
        with self.assertRaisesRegex(ValueError, "Unexpected native package entries"):
            audit.audit(self.root)
        (self.root / "cmlauncher-pre-logo-running.exe").unlink()
        helper = self.root / "steam-helper"
        helper.mkdir()
        (helper / "junk.bin").write_bytes(b"MZ" + bytes(128))
        with self.assertRaisesRegex(ValueError, "Unexpected executable"):
            audit.check_tree(self.root, binaries={"cmlauncher"})

    def test_legacy_staging_rejects_old_executable_before_archiving(self):
        (self.root / "CMLauncher.deps.json").write_text(
            '{"runtimeTarget":{"name":"test"},"targets":{"test":{"app":{"runtime":{"CMLauncher.dll":{}}}}}}')
        (self.root / "cmlauncher-old.exe").write_bytes(b"MZ")
        with self.assertRaisesRegex(ValueError, "Unexpected executable"):
            audit.audit(self.root, legacy=True)

    def test_rejects_cache_directory_name_header_and_embedded_record(self):
        (self.root / "artwork").mkdir()
        with self.assertRaisesRegex(ValueError, "local artwork directory"):
            audit.check_tree(self.root)
        (self.root / "artwork").rmdir()
        file = self.root / "block-thumbnails.bin"
        file.write_bytes(b"partial")
        with self.assertRaisesRegex(ValueError, "Loose artwork"):
            audit.check_tree(self.root)
        file.unlink()
        file = self.root / "renamed.dat"
        pixels = bytes(44 * 64 * 64 * 4)
        cache = audit.CACHE + b"\x01" + bytes(32) + hashlib.sha256(pixels).digest() + pixels
        file.write_bytes(cache)
        with self.assertRaisesRegex(ValueError, "unexpected extension"):
            audit.check_tree(self.root)
        file.write_bytes(b"executable" + cache)
        with self.assertRaisesRegex(ValueError, "Embedded player thumbnail cache"):
            audit.check_binary(file, set())
