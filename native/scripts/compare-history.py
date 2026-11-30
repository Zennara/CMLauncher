"""Inventory and compare Steam snapshot files and consistently decompiled types.

Read-only inputs; research outputs are resumable. No authentication or network.
Run again as download-history.py adds records to snapshots.json. Comparisons use
the preceding stable release for non-beta builds and the preceding catalog build
for beta builds. Missing snapshots never change the comparison baseline.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import difflib
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import time

from history_baselines import comparison_pairs

SCHEMA = 1
TOOL_VERSION = "8.2.0.7535"
SOURCE_SCHEMA = 2


def safe_path(path):
    path = Path(os.path.abspath(path))
    for ancestor in (path, *path.parents):
        try:
            stat = ancestor.lstat()
            if ancestor.is_symlink() or getattr(stat, "st_file_attributes", 0) & 1024:
                raise RuntimeError(f"Refusing linked research path: {ancestor}")
        except FileNotFoundError:
            pass
    return path


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_json(path, value):
    safe_path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    safe_path(temporary)
    temporary.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    temporary.replace(path)


def managed_pe(path):
    if path.suffix.lower() not in (".dll", ".exe"):
        return False
    try:
        with path.open("rb") as stream:
            header = stream.read(64)
            if header[:2] != b"MZ" or len(header) < 64:
                return False
            stream.seek(struct.unpack_from("<I", header, 60)[0])
            pe = stream.read(24)
            if pe[:4] != b"PE\0\0":
                return False
            optional = stream.read(struct.unpack_from("<H", pe, 20)[0])
            magic = struct.unpack_from("<H", optional)[0]
            directory = 96 if magic == 0x10B else 112 if magic == 0x20B else None
            return directory is not None and struct.unpack_from("<II", optional, directory + 14 * 8) != (0, 0)
    except (OSError, struct.error):
        return False


def inventory(build, output):
    root = safe_path(build["path"])
    target = output / "inventories" / (build["manifest_id"] + ".json")
    previous = {}
    if target.is_file():
        old = json.loads(target.read_text(encoding="utf-8"))
        if old.get("path") == str(root) and old.get("schema") == SCHEMA:
            previous = old["files"]
    files = {}
    def failed_walk(error):
        raise error
    for directory, names, leaves in os.walk(root, followlinks=False, onerror=failed_walk):
        names[:] = sorted(n for n in names if n != ".cm-launcher-parts")
        for name in names:
            safe_path(Path(directory) / name)
        for name in sorted(leaves):
            if name == ".cm-launcher-download.json":
                continue
            path = safe_path(Path(directory) / name)
            relative = path.relative_to(root).as_posix()
            stat = path.stat()
            old = previous.get(relative, {})
            if old.get("size") == stat.st_size and old.get("mtime_ns") == stat.st_mtime_ns:
                files[relative] = old
            else:
                files[relative] = {"sha256": sha256(path), "size": stat.st_size,
                                   "mtime_ns": stat.st_mtime_ns, "managed": managed_pe(path)}
    result = {**build, "schema": SCHEMA, "path": str(root), "files": files}
    write_json(target, result)
    return result


def source_key(file, files):
    # Reference assembly changes can alter decompilation even for identical input
    # bytes. Cache by input + managed dependency context, not just assembly hash.
    references = {name: item["sha256"] for name, item in files.items() if item["managed"]}
    context = hashlib.sha256(json.dumps(references, sort_keys=True).encode()).hexdigest()[:16]
    return file["sha256"] + "-" + context


def decompile(item, tool, output):
    key, assembly, reference = item
    root = output / "sources" / key
    marker = root / "complete.json"
    if marker.is_file():
        saved = json.loads(marker.read_text(encoding="utf-8"))
        if saved.get("tool_version") == TOOL_VERSION:
            complete_set = validate_source_cache(saved, root)
            if complete_set:
                # Upgrade older complete manifests only after every recorded hash
                # and the full C#/resource file set have been verified.
                if saved.get("source_schema") != SOURCE_SCHEMA:
                    saved["source_schema"] = SOURCE_SCHEMA
                    write_json(marker, saved)
                return key, saved
    safe_path(root)
    root.mkdir(parents=True, exist_ok=True)
    # An interrupted output is preserved rather than silently overwritten.
    attempt = root / ("attempt-" + str(time.time_ns()))
    attempt.mkdir()
    command = [str(tool), "--disable-updatecheck", "-p", "-r", str(reference),
               "-o", str(attempt), str(assembly)]
    environment = dict(os.environ, DOTNET_ROLL_FORWARD="Major")
    with (attempt / "decompile.log").open("w", encoding="utf-8") as log:
        run = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, env=environment,
                             timeout=600, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    sources = {}
    for path in sorted(p for p in attempt.rglob("*") if p.suffix in (".cs", ".resx")):
        text = normalized(path)
        sources[path.relative_to(attempt).as_posix()] = hashlib.sha256(text.encode()).hexdigest()
    result = {"tool_version": TOOL_VERSION, "source_schema": SOURCE_SCHEMA,
              "input": str(assembly), "references": str(reference),
              "output": str(attempt), "exit_code": run.returncode, "sources": sources}
    if run.returncode != 0 or not sources:
        write_json(attempt / "failure.json", result)
        raise RuntimeError(f"Decompilation failed: {assembly}; see {attempt / 'decompile.log'}")
    write_json(marker, result)
    return key, result


def normalized(path):
    return "\n".join(line.rstrip() for line in path.read_text(encoding="utf-8-sig").splitlines()) + "\n"


def validate_source_cache(saved, root):
    """Do not let missing or edited decompiler output become historical evidence."""
    try:
        directory = safe_path(saved["output"])
        directory.relative_to(safe_path(root))
        if not directory.is_dir() or not saved["sources"]:
            raise ValueError("Output directory or source list is missing")
        for relative, expected in saved["sources"].items():
            path = safe_path(directory / relative)
            path.relative_to(directory)
            if not path.is_file() or hashlib.sha256(normalized(path).encode()).hexdigest() != expected:
                raise ValueError(f"Source is missing or altered: {relative}")
        actual = {p.relative_to(directory).as_posix() for p in directory.rglob("*")
                  if p.suffix in (".cs", ".resx")}
        if actual != set(saved["sources"]):
            if saved.get("source_schema") == SOURCE_SCHEMA:
                raise ValueError("Source/resource file set changed")
            # Early caches recorded C# only. Preserve them, but regenerate from
            # the verified assembly rather than trusting unrecorded resources.
            return False
        return True
    except (OSError, KeyError, TypeError, ValueError) as error:
        raise RuntimeError(f"Cached decompilation is corrupt: {root}. Inputs and outputs were preserved. {error}") from None


def require_verified(build):
    if build.get("status") != "downloaded-verified":
        raise RuntimeError(f"Cannot compare unverified snapshot {build.get('manifest_id', 'unknown')}; "
                           "download and verify it through Steam first.")


def compare(previous, current, sources, output):
    require_verified(previous)
    require_verified(current)
    baseline, target = previous["manifest_id"], current["manifest_id"]
    destination = output / "diffs" / f"{target}-from-{baseline}"
    safe_path(destination).mkdir(parents=True, exist_ok=True)
    before, after = previous["files"], current["files"]
    added = sorted(after.keys() - before.keys())
    removed = sorted(before.keys() - after.keys())
    changed = sorted(name for name in before.keys() & after.keys()
                     if before[name]["sha256"] != after[name]["sha256"])
    report = {"version": current["version"], "manifest_id": target,
              "branch": current["branch"], "timestamp": current["timestamp"],
              "previous_version": previous["version"], "previous_manifest_id": baseline,
              "verification_status": current["status"], "previous_verification_status": previous["status"],
              "added_files": added, "removed_files": removed, "changed_files": changed,
              "assemblies": [], "scope": "Evidence only; semantic notes require review."}
    for name in sorted(set(added + removed + changed)):
        old, new = before.get(name), after.get(name)
        if not ((old and old["managed"]) or (new and new["managed"])):
            continue
        old_source = sources[source_key(old, before)] if old and old["managed"] else None
        new_source = sources[source_key(new, after)] if new and new["managed"] else None
        old_files = old_source["sources"] if old_source else {}
        new_files = new_source["sources"] if new_source else {}
        types = []
        for filename in sorted(old_files.keys() | new_files.keys()):
            if old_files.get(filename) == new_files.get(filename):
                continue
            old_text = normalized(Path(old_source["output"]) / filename) if filename in old_files else ""
            new_text = normalized(Path(new_source["output"]) / filename) if filename in new_files else ""
            diff = "".join(difflib.unified_diff(old_text.splitlines(True), new_text.splitlines(True),
                                               fromfile=f"{baseline}/{name}/{filename}",
                                               tofile=f"{target}/{name}/{filename}", n=4))
            diff_path = destination / "source" / name / (filename + ".diff")
            safe_path(diff_path).parent.mkdir(parents=True, exist_ok=True)
            diff_path.write_text(diff, encoding="utf-8")
            types.append({"type_file": filename, "kind": "resource" if filename.endswith(".resx") else "source", "diff": str(diff_path),
                          "before_lines": len(old_text.splitlines()), "after_lines": len(new_text.splitlines())})
        report["assemblies"].append({"file": name, "before_sha256": old["sha256"] if old else None,
                                     "after_sha256": new["sha256"] if new else None,
                                     "changed_types": types})
    write_json(destination / "summary.json", report)
    return report


def analyze(args):
    output, tool = safe_path(args.output), safe_path(args.ilspy)
    output.mkdir(parents=True, exist_ok=True)
    catalog = json.loads((Path(__file__).resolve().parents[2] / "data/cmz-manifests.json").read_text(encoding="utf-8"))
    comparisons = list(comparison_pairs(catalog))
    catalog = [build for _, build in comparisons]
    available = {}
    if args.snapshots.is_file():
        for build in json.loads(args.snapshots.read_text(encoding="utf-8")):
            available[build["manifest_id"]] = build
    if args.cache_root:
        for build in catalog:
            path = safe_path(args.cache_root / build["manifest_id"])
            if (path / "CastleMinerZ.exe").is_file():
                available.setdefault(build["manifest_id"], dict(build, path=str(path), status="existing-cache"))
    inventories = {}
    for build in reversed(catalog):
        manifest = build["manifest_id"]
        if manifest in available:
            snapshot = available[manifest]
            if not args.inventory_only:
                require_verified(snapshot)
            # Catalog metadata remains authoritative even if a report was edited.
            inventories[manifest] = inventory(dict(build, path=snapshot["path"], status=snapshot["status"]), output)
            print(f"Inventoried {build['version']}", flush=True)
    write_json(output / "coverage.json", {"available": list(inventories),
                                          "missing": [b["manifest_id"] for b in catalog if b["manifest_id"] not in inventories]})
    if args.inventory_only:
        return len(inventories) == len(catalog)
    version = subprocess.check_output([str(tool), "--version"], text=True,
                                       env=dict(os.environ, DOTNET_ROLL_FORWARD="Major"))
    if f"ilspycmd: {TOOL_VERSION}" not in version:
        raise RuntimeError("Unexpected ILSpy version; do not mix decompiler versions.")
    work = {}
    for item in inventories.values():
        for name, file in item["files"].items():
            if file["managed"]:
                key = source_key(file, item["files"])
                work.setdefault(key, (key, Path(item["path"]) / name, Path(item["path"])))
    sources = {}
    with ThreadPoolExecutor(max_workers=2) as pool:
        futures = [pool.submit(decompile, item, tool, output) for item in work.values()]
        for future in as_completed(futures):
            key, source = future.result()
            sources[key] = source
            print(f"Source ready {len(sources)}/{len(work)}: {Path(source['input']).name}", flush=True)
    summaries = []
    for previous, current in reversed(comparisons):
        if previous is None:
            continue
        old, new = inventories.get(previous["manifest_id"]), inventories.get(current["manifest_id"])
        if old and new:
            report = compare(old, new, sources, output)
            summaries.append(report)
            print(f"Compared {current['version']} from {previous['version']}: "
                  f"{len(report['changed_files'])} changed files", flush=True)
    write_json(output / "comparisons.json", summaries)
    return len(inventories) == len(catalog)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--snapshots", required=True, type=Path)
    parser.add_argument("--ilspy", default="E:/Odin/cmz-research/tools/ilspycmd.exe", type=Path)
    parser.add_argument("--cache-root", type=Path)
    parser.add_argument("--inventory-only", action="store_true")
    parser.add_argument("--watch", action="store_true", help="Wait for new completed snapshots, then analyze them.")
    args = parser.parse_args()
    last = None
    while True:
        signature = sha256(args.snapshots) if args.snapshots.is_file() else "missing"
        if signature != last:
            try:
                complete = analyze(args)
            except json.JSONDecodeError:
                if not args.watch:
                    raise
                time.sleep(2)
                continue
            last = signature
            if complete or not args.watch:
                return
            print("Waiting for more verified snapshots.", flush=True)
        if not args.watch:
            return
        time.sleep(10)


if __name__ == "__main__":
    main()
