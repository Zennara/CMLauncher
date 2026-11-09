"""Download catalog snapshots through the helper using the launcher's saved session.

Windows research utility. Secrets stay in memory and the helper's stdin pipe.
Never logs raw helper events, account identifiers, or authentication payloads.
Existing installations and version caches are read-only inputs.
"""
import argparse
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time


def saved_session():
    class Credential(ctypes.Structure):
        _fields_ = [("Flags", wintypes.DWORD), ("Type", wintypes.DWORD),
                    ("TargetName", wintypes.LPWSTR), ("Comment", wintypes.LPWSTR),
                    ("LastWritten", wintypes.FILETIME), ("CredentialBlobSize", wintypes.DWORD),
                    ("CredentialBlob", ctypes.POINTER(ctypes.c_ubyte)),
                    ("Persist", wintypes.DWORD), ("AttributeCount", wintypes.DWORD),
                    ("Attributes", ctypes.c_void_p), ("TargetAlias", wintypes.LPWSTR),
                    ("UserName", wintypes.LPWSTR)]
    api = ctypes.WinDLL("advapi32", use_last_error=True)
    api.CredReadW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
                             ctypes.POINTER(ctypes.POINTER(Credential))]
    api.CredReadW.restype = wintypes.BOOL
    api.CredFree.argtypes = [ctypes.c_void_p]
    pointer = ctypes.POINTER(Credential)()
    if not api.CredReadW("steam-session-v1.CastleMinerLauncher", 1, 0, ctypes.byref(pointer)):
        raise RuntimeError("Sign in through the launcher first; no saved session is available.")
    try:
        if pointer.contents.CredentialBlobSize > 24576:
            raise RuntimeError("Saved session is invalid; sign in through the launcher again.")
        try:
            record = json.loads(ctypes.string_at(pointer.contents.CredentialBlob,
                                               pointer.contents.CredentialBlobSize))
            if not all(isinstance(record.get(k), str) and record[k] for k in ("username", "refresh_token")):
                raise ValueError()
            return {k: record[k] for k in ("username", "refresh_token")}
        except Exception:
            raise RuntimeError("Saved session is invalid; sign in through the launcher again.") from None
    finally:
        api.CredFree(pointer)


def safe_path(path):
    path = Path(os.path.abspath(path))
    for part in (path, *path.parents):
        try:
            if part.lstat().st_file_attributes & 1024:
                raise RuntimeError("Research paths cannot contain junctions or symbolic links.")
        except FileNotFoundError:
            pass
    return path


class Helper:
    def __init__(self, executable):
        self.process = subprocess.Popen([str(executable)], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                        text=True, encoding="utf-8",
                                        creationflags=subprocess.CREATE_NO_WINDOW)
        self.events = queue.Queue(maxsize=128)
        self.counter = 0
        def read():
            for line in self.process.stdout:
                try:
                    self.events.put(json.loads(line))
                except ValueError:
                    self.events.put({"type": "invalid"})
            self.events.put({"type": "closed"})
        threading.Thread(target=read, daemon=True).start()

    def request(self, command, _busy_retries=0, _transient_retries=0, **fields):
        self.counter += 1
        request_id = str(self.counter)
        self.process.stdin.write(json.dumps(dict(id=request_id, command=command, **fields)) + "\n")
        self.process.stdin.flush()
        last_percent = -10
        deadline = time.monotonic() + 3600
        while time.monotonic() < deadline:
            try:
                event = self.events.get(timeout=120)
            except queue.Empty:
                raise RuntimeError("Steam helper stopped responding.") from None
            kind = event.get("type")
            if kind in ("closed", "invalid"):
                raise RuntimeError("Steam helper disconnected or returned an invalid event.")
            if event.get("id") != request_id:
                continue
            if kind == "hello":
                if event.get("protocol") != 2:
                    raise RuntimeError("Steam helper protocol mismatch.")
                return
            if kind == "complete":
                # Login completion contains a bearer token. Never persist/log it.
                return
            if kind == "challenge":
                raise RuntimeError("Steam Guard is required. Sign in through the launcher again.")
            if kind == "error":
                if event.get("message") == "Another Steam operation is active." and _busy_retries < 5:
                    time.sleep(0.2)
                    return self.request(command, _busy_retries=_busy_retries + 1,
                                        _transient_retries=_transient_retries, **fields)
                # Log only known static diagnostics or a constrained exception
                # type, never arbitrary error payloads or authentication values.
                message = event.get("message", "")
                http = re.fullmatch(r"Steam CDN (manifest|chunk) request failed \(HTTP ([0-9]{3})\)\.", message)
                if http:
                    if command == "download" and int(http[2]) in {429, 500, 502, 503, 504} and _transient_retries < 3:
                        print(f"Steam HTTP {http[2]}; retrying transfer ({_transient_retries + 1}/3).", flush=True)
                        time.sleep(5 * 2 ** _transient_retries)
                        return self.request(command, _transient_retries=_transient_retries + 1, **fields)
                    raise RuntimeError(message)
                match = re.fullmatch(r"Steam operation failed \(([A-Za-z0-9_.]+)\)\. Check your connection and try again\.", message)
                if match:
                    if command == "download" and match[1] in {"SteamKitWebRequestException", "HttpRequestException", "IOException", "TaskCanceledException"} and _transient_retries < 3:
                        print(f"Retrying interrupted transfer ({_transient_retries + 1}/3); completed files are retained.", flush=True)
                        time.sleep(2 ** (_transient_retries + 1))
                        return self.request(command, _transient_retries=_transient_retries + 1, **fields)
                    raise RuntimeError("Steam operation failed: " + match[1])
                if message in {
                    "Steam did not authorize this historical manifest. Check ownership and branch access.",
                    "This staging directory contains files from an interrupted attempt. Start a new download stage.",
                    "The download stage contains files not listed in the Steam manifest.",
                    "A downloaded Steam file failed SHA-1 verification.",
                    "Steam returned no usable content servers.",
                }:
                    raise RuntimeError(message)
                raise RuntimeError("Steam rejected or could not complete the request.")
            if kind == "progress" and event.get("total", 0) > 0:
                percent = int(100 * event.get("completed", 0) / event["total"])
                if percent >= last_percent + 10:
                    print(f"  {percent}% ({event['total']} bytes)", flush=True)
                    last_percent = percent
        raise RuntimeError("Steam request exceeded its time limit.")

    def close(self):
        try:
            self.process.stdin.write('{"id":"quit","command":"quit"}\n')
            self.process.stdin.flush()
            self.process.wait(timeout=10)
        except (OSError, subprocess.TimeoutExpired):
            self.process.terminate()
            self.process.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--helper", required=True, type=Path)
    parser.add_argument("--reuse-root", action="append", default=[], type=Path,
                        help="Read-only collection whose immediate children are game snapshots")
    args = parser.parse_args()
    root = safe_path(args.output)
    root.mkdir(parents=True, exist_ok=True)
    repo = Path(__file__).resolve().parents[2]
    catalog = json.loads((repo / "data/cmz-manifests.json").read_text(encoding="utf-8"))
    sources = []
    for collection in args.reuse_root:
        for candidate in safe_path(collection).iterdir():
            candidate = safe_path(candidate)
            if candidate.is_dir() and (candidate / "CastleMinerZ.exe").is_file():
                sources.append(str(candidate))
    index = []
    report = safe_path(root / "snapshots.json")
    if report.exists() and not report.is_file():
        raise RuntimeError("Research report path is not a file.")
    helper = None
    try:
        for build in catalog:
            if (root / "stop.request").exists():
                print("Stopped between snapshots; verified inputs retained.", flush=True)
                return
            manifest = str(build["manifest_id"])
            if not manifest.isdecimal():
                raise RuntimeError("Invalid catalog manifest.")
            destination = safe_path(root / manifest)
            entry = dict(build)
            if helper is None:
                helper = Helper(safe_path(args.helper))
                helper.request("hello")
                helper.request("login_refresh", **saved_session())
                print("Steam session restored.", flush=True)
            print(f"Downloading/verifying {build['version']} [{manifest}]", flush=True)
            helper.request("download", app_id=253430, depot_id=253431,
                           manifest_id=manifest, branch=build.get("branch", "public"),
                           destination=str(destination), reuse_sources=list(reversed(sources[-128:])))
            entry.update(path=str(destination), status="downloaded-verified")
            sources = [source for source in sources if source != str(destination)]
            sources.append(str(destination))
            index.append(entry)
            temporary = safe_path(report.with_suffix(".json.tmp"))
            temporary.write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8")
            safe_path(report)
            temporary.replace(report)
            print(f"Ready {len(index)}/{len(catalog)}: {build['version']}", flush=True)
    finally:
        if helper is not None:
            helper.close()


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        # Never format third-party, decoding, or OS exceptions that may carry data.
        print(str(error) if type(error) is RuntimeError else "Research download failed; inputs were retained.", flush=True)
        raise SystemExit(1)
