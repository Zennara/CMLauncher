"""Import the original game's notes without assigning them to unrelated Steam builds.

Usage: python native/scripts/import-release-notes.py <ReleaseNotesScreen.cs>
"""
import hashlib
import json
import re
import sys
from pathlib import Path


def extract(source: str) -> list[dict]:
    sections = []
    for line_number, line in enumerate(source.splitlines(), 1):
        match = re.search(r'AddCreditsItem\(("(?:[^"\\]|\\.)*")(, ItemTypes.Header)?\);', line)
        if not match:
            continue
        text = json.loads(match[1])
        if match[2]:
            sections.append({"version": text, "source_line": line_number, "changes": []})
        elif sections and text.strip():
            sections[-1]["changes"].append(text)
    if not sections or any(not section["changes"] for section in sections):
        raise ValueError("Release note headers or their contents are missing")
    return sections


if __name__ == "__main__":
    source = Path(sys.argv[1]).read_bytes()
    document = {
        "source": "CMZ-Source/Code/CastleMinerZ/DNA.CastleMinerZ.UI/ReleaseNotesScreen.cs",
        "source_sha256": hashlib.sha256(source).hexdigest(),
        "releases": extract(source.decode("utf-8-sig")),
    }
    output = Path(__file__).resolve().parents[1] / "data/release-notes.json"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"Imported {len(document['releases'])} original release sections")
