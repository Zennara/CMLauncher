"""Validate build-note identities, chronological baselines and retained evidence."""
import argparse
import json
from pathlib import Path

from history_baselines import comparison_pairs


def validate(notes, catalog, evidence_root):
    comparisons = {current["manifest_id"]: (previous, current)
                   for previous, current in comparison_pairs(catalog)}
    seen = set()
    for note in notes["builds"]:
        manifest = note["manifest_id"]
        if manifest not in comparisons or manifest in seen:
            raise ValueError("Unknown or duplicate note manifest: " + manifest)
        seen.add(manifest)
        previous, current = comparisons[manifest]
        if note["version"] != current["version"]:
            raise ValueError("Version label does not match manifest: " + manifest)
        if previous is None:
            if note["assessment"] != "baseline" or note["previous_manifest_id"] is not None or note["previous_version"] is not None:
                raise ValueError("Build without an eligible predecessor must be a comparison baseline")
        else:
            if note["assessment"] != "source-reviewed" or note["previous_manifest_id"] != previous["manifest_id"] or note["previous_version"] != previous["version"]:
                raise ValueError("Incorrect predecessor: " + manifest)
            if not note["changes"] or not all(isinstance(change, str) and change.strip() for change in note["changes"]):
                raise ValueError("Missing reviewed changes: " + manifest)
            if not note["evidence"]:
                raise ValueError("Missing evidence: " + manifest)
            summary_path = evidence_root / "analysis/diffs" / f"{manifest}-from-{previous['manifest_id']}" / "summary.json"
            if not any((evidence_root / reference.split(": ", 1)[0]).resolve().is_relative_to(summary_path.parent.resolve())
                       for reference in note["evidence"]):
                raise ValueError("Missing direct comparison evidence: " + manifest)
            summary = json.loads(summary_path.read_text(encoding="utf-8"))
            if summary["manifest_id"] != manifest or summary["previous_manifest_id"] != previous["manifest_id"]:
                raise ValueError("Comparison identity mismatch: " + manifest)
            if summary.get("verification_status") != "downloaded-verified" or summary.get("previous_verification_status") != "downloaded-verified":
                raise ValueError("Comparison inputs lack verified provenance: " + manifest)
        for reference in note["evidence"]:
            relative = Path(reference.split(": ", 1)[0])
            target = (evidence_root / relative).resolve()
            if not target.is_relative_to(evidence_root.resolve()) or not target.is_file():
                raise ValueError("Missing or out-of-scope evidence: " + reference)
    return [current["version"] for _, current in reversed(comparisons.values()) if current["manifest_id"] not in seen]


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--evidence-root", required=True, type=Path)
    parser.add_argument("--require-complete", action="store_true")
    args = parser.parse_args()
    native = Path(__file__).resolve().parents[1]
    notes = json.loads((native / "data/build-notes.json").read_text(encoding="utf-8"))
    catalog = json.loads((native.parent / "data/cmz-manifests.json").read_text(encoding="utf-8"))
    missing = validate(notes, catalog, args.evidence_root)
    print(json.dumps({"reviewed_or_baseline": len(notes["builds"]), "catalog_builds": len(catalog), "missing": missing}))
    raise SystemExit(1 if args.require_complete and missing else 0)
