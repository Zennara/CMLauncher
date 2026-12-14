"""Collect dependency license files and exact locked-package metadata for a local package."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="New third-party directory")
    parser.add_argument("--target", required=True)
    args = parser.parse_args()
    native = Path(__file__).resolve().parent.parent
    if args.output.exists():
        parser.error("output must be a new directory")
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--manifest-path", str(native / "Cargo.toml"), "--filter-platform", args.target,
    ]))
    used = {node["id"] for node in metadata["resolve"]["nodes"]}
    packages = [p for p in metadata["packages"] if p["id"] in used and p["source"]]
    args.output.mkdir(parents=True)
    manifest = []
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        source = Path(package["manifest_path"]).parent.resolve()
        destination = args.output / f'{package["name"]}-{package["version"]}'
        candidates = set()
        for pattern in ("LICENSE*", "LICENCE*", "COPYING*", "NOTICE*", "license*", "licence*"):
            candidates.update(p for p in source.glob(pattern) if p.is_file())
        if package["name"] == "sdl3-src":
            # The wrapper and the bundled C library have separate notices.
            candidates.add(source / "SDL" / "LICENSE.txt")
        if package.get("license_file"):
            candidates.add(source / package["license_file"])
        copied = []
        for candidate in sorted(candidates):
            if not candidate.is_file() or not candidate.resolve().is_relative_to(source):
                continue
            destination.mkdir(exist_ok=True)
            shutil.copyfile(candidate, destination / candidate.name)
            copied.append(candidate.name)
        manifest.append({"name": package["name"], "version": package["version"],
                         "license": package.get("license"), "repository": package.get("repository"),
                         "source": package["source"], "files": copied})
    (args.output / "dependencies.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    absent = [p["name"] + " " + p["version"] for p in manifest if not p["files"]]
    (args.output / "README.txt").write_text(
        f"Locked Rust dependency notices for {args.target}.\n"
        "The JSON manifest contains each package's declared license and source.\n"
        "Review exact release obligations before public distribution.\n"
        + ("Packages without root-level license text: " + ", ".join(absent) + "\n" if absent else "All packages supplied root-level license text.\n"),
        encoding="utf-8",
    )
    print(f"Collected {len(packages)} packages; {len(absent)} without root-level license text.")


if __name__ == "__main__":
    main()
