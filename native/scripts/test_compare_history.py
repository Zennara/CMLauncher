"""Focused tests for evidence generation; all fixtures stay in the task area."""
import importlib.util
import hashlib
import json
import os
from pathlib import Path
import sys
import unittest
import uuid

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("compare_history", Path(__file__).with_name("compare-history.py"))
history = importlib.util.module_from_spec(spec)
spec.loader.exec_module(history)
spec = importlib.util.spec_from_file_location("validate_build_notes", Path(__file__).with_name("validate-build-notes.py"))
validator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(validator)


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        root = Path(os.environ.get("CM_HISTORY_TEST_ROOT", "E:/Odin/scratch/cmlauncher/history-20261109/tests"))
        self.root = root / str(uuid.uuid4())
        self.root.mkdir(parents=True)

    def test_beta_uses_adjacent_build_and_public_uses_last_public(self):
        branches = ["beta", "public", "beta", "beta", "public", "public"]
        catalog = [dict(manifest_id=str(i), version=f"1.0b{i}", branch=branch,
                        timestamp=f"2025-01-0{i + 1}T00:00:00+00:00")
                   for i, branch in enumerate(branches)]
        pairs = list(history.comparison_pairs(reversed(catalog)))
        self.assertEqual([(previous and previous["manifest_id"], build["manifest_id"])
                          for previous, build in pairs],
                         [(None, "0"), (None, "1"), ("1", "2"), ("2", "3"), ("1", "4"), ("4", "5")])

        baseline, stable = pairs[4]
        evidence = Path("analysis/diffs/4-from-1/summary.json")
        summary = dict(manifest_id="4", previous_manifest_id="1", verification_status="downloaded-verified",
                       previous_verification_status="downloaded-verified")
        history.write_json(self.root / evidence, summary)
        note = dict(manifest_id="4", version=stable["version"], assessment="source-reviewed",
                    previous_manifest_id="1", previous_version=baseline["version"], changes=["Stable change"],
                    evidence=[evidence.as_posix()])
        self.assertEqual(len(validator.validate({"builds": [note]}, catalog, self.root)), 5)
        with self.assertRaisesRegex(ValueError, "Incorrect predecessor"):
            validator.validate({"builds": [dict(note, previous_manifest_id="3", previous_version=catalog[3]["version"])]},
                               catalog, self.root)
        with self.assertRaisesRegex(ValueError, "Missing direct comparison evidence"):
            validator.validate({"builds": [dict(note, evidence=["analysis/diffs/4-from-3/summary.json"])]},
                               catalog, self.root)

    def test_inventory_detects_changes_and_excludes_helper_metadata(self):
        build = self.root / "build"
        build.mkdir()
        (build / "content.txt").write_bytes(b"first")
        (build / ".cm-launcher-download.json").write_text("{}")
        record = dict(path=str(build), manifest_id="123", version="v1")
        first = history.inventory(record, self.root / "evidence")
        self.assertEqual(list(first["files"]), ["content.txt"])
        (build / "content.txt").write_bytes(b"second-version")
        second = history.inventory(record, self.root / "evidence")
        self.assertNotEqual(first["files"]["content.txt"]["sha256"], second["files"]["content.txt"]["sha256"])

    def test_changed_dependency_changes_source_cache_identity(self):
        assembly = dict(sha256="a" * 64, managed=True)
        dependency = dict(sha256="b" * 64, managed=True)
        first = history.source_key(assembly, {"game.exe": assembly, "api.dll": dependency})
        second = history.source_key(assembly, {"game.exe": assembly, "api.dll": dict(dependency, sha256="c" * 64)})
        self.assertNotEqual(first, second)

    def test_diff_records_explicit_predecessor_and_exact_source_evidence(self):
        old_root, new_root = self.root / "old", self.root / "new"
        old_root.mkdir()
        new_root.mkdir()
        (old_root / "Game.cs").write_text("class Game { int limit = 64; }\n", encoding="utf-8")
        (new_root / "Game.cs").write_text("class Game { int limit = 999; }\n", encoding="utf-8")
        old_file = dict(sha256="old", managed=True)
        new_file = dict(sha256="new", managed=True)
        old = dict(version="1.0-beta", manifest_id="100", status="downloaded-verified", files={"game.exe": old_file, "removed.xnb": dict(sha256="x", managed=False)})
        new = dict(version="1.0", manifest_id="200", branch="public", status="downloaded-verified", timestamp="2025-01-02T00:00:00Z",
                   files={"game.exe": new_file, "added.xnb": dict(sha256="y", managed=False)})
        sources = {
            history.source_key(old_file, old["files"]): dict(output=str(old_root), sources={"Game.cs": "old"}),
            history.source_key(new_file, new["files"]): dict(output=str(new_root), sources={"Game.cs": "new"}),
        }
        result = history.compare(old, new, sources, self.root / "evidence")
        self.assertEqual(result["previous_manifest_id"], "100")
        self.assertEqual(result["added_files"], ["added.xnb"])
        self.assertEqual(result["removed_files"], ["removed.xnb"])
        diff = Path(result["assemblies"][0]["changed_types"][0]["diff"]).read_text()
        self.assertIn("-class Game { int limit = 64; }", diff)
        self.assertIn("+class Game { int limit = 999; }", diff)
        self.assertEqual(json.loads((self.root / "evidence/diffs/200-from-100/summary.json").read_text())["manifest_id"], "200")
        self.assertEqual(result["verification_status"], "downloaded-verified")
        self.assertEqual(result["previous_verification_status"], "downloaded-verified")

    def test_unverified_input_cannot_become_comparison_evidence(self):
        verified = dict(manifest_id="100", status="downloaded-verified")
        unverified = dict(manifest_id="200", status="existing-cache")
        output = self.root / "evidence"
        for previous, current in ((unverified, verified), (verified, unverified)):
            with self.assertRaisesRegex(RuntimeError, "Cannot compare unverified snapshot"):
                history.compare(previous, current, {}, output)
        self.assertFalse(output.exists())

    def test_cached_decompilation_rejects_altered_or_missing_source(self):
        output = self.root / "evidence"
        key = "cache-key"
        root = output / "sources" / key
        source = root / "attempt-original"
        source.mkdir(parents=True)
        path = source / "Game.cs"
        path.write_text("class Game { int limit = 64; }\n", encoding="utf-8")
        saved = dict(tool_version=history.TOOL_VERSION, source_schema=history.SOURCE_SCHEMA,
                     output=str(source), sources={"Game.cs": hashlib.sha256(history.normalized(path).encode()).hexdigest()})
        history.write_json(root / "complete.json", saved)
        item = key, self.root / "game.exe", self.root
        self.assertEqual(history.decompile(item, self.root / "unused-tool.exe", output)[1], saved)
        path.write_text("class Game { int limit = 999; }\n", encoding="utf-8")
        with self.assertRaisesRegex(RuntimeError, "Cached decompilation is corrupt"):
            history.decompile(item, self.root / "unused-tool.exe", output)
        self.assertTrue(path.is_file())
        saved["sources"] = {"Missing.cs": "not-a-hash"}
        history.write_json(root / "complete.json", saved)
        with self.assertRaisesRegex(RuntimeError, "Cached decompilation is corrupt"):
            history.decompile(item, self.root / "unused-tool.exe", output)
        self.assertTrue(path.is_file())


if __name__ == "__main__":
    unittest.main()
