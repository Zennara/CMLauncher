"""Check staged CMLauncher or legacy WPF packages before distribution."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import struct


BRAND = Path(__file__).resolve().parents[1] / "crates/launcher-app/assets"
# The project owner approved the original Catapult icon from commit 6237140.
WINDOW_PNG = "a6740d50dad7d08ec40aabe87b112ab8fc7bbdfe5f82c88e10b3be29a6e5fe0b"
WINDOWS_ICO = "25674fffbf8f5f185a7d0bade209db3ebf202158fdefaff4dd314c2b19a3ca5a"
# eframe 0.38.0/data/icon.png, embedded by epi_integration.rs.
EFRAME_PNG = "9e076c34e32a0b0ef35c62ebf6be8b5594a4601e7bcd478b681e9eff1f327973"
REDUX_PNG = "42215770c498423991684792b9eaa2dfdeb024dadb23f12de80dff7e637a14fe"
REDUX_BACKGROUND_PNG = "484c7e8a5a06df499ad5e11a0636477b74be875b24c46eea46a4031d3d4f2f29"
REDUX_LOGO_PNG = "8f8f62cca473d2dd20e386485151bb41b8b06781c13ce39d3fccf5512f98ba6c"
REDUX_ART = {REDUX_PNG, REDUX_BACKGROUND_PNG, REDUX_LOGO_PNG}
PNG = b"\x89PNG\r\n\x1a\n"
JPEG = b"\xff\xd8\xff"
CACHE = b"CATBLOCK"
MEDIA = {
    ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".ico", ".svg", ".webp", ".tga",
    ".dds", ".rgba", ".xnb", ".xwb", ".xsb", ".xgs", ".wav", ".wma", ".ogg",
    ".fbx", ".x", ".zip", ".7z", ".tar", ".gz", ".rar",
}
LOCAL_DIRS = {".castleminer", "artwork", "assets", "content", "librarycache"}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def brand_frames():
    png = (BRAND / "cmlauncher.png").read_bytes()
    ico = (BRAND / "cmlauncher.ico").read_bytes()
    if sha(png) != WINDOW_PNG or sha(ico) != WINDOWS_ICO:
        raise ValueError("CMLauncher branding differs from the reviewed artwork")
    count = struct.unpack_from("<H", ico, 4)[0]
    frames = set()
    for entry in range(count):
        length, start = struct.unpack_from("<II", ico, 6 + 16 * entry + 8)
        frames.add(sha(ico[start:start + length]))
    return frames


def png_hashes(data):
    # A decoder also contains the PNG signature as a constant. Only count
    # complete PNGs with an IHDR and bounded chunks through a zero-length IEND.
    for match in re.finditer(re.escape(PNG + b"\0\0\0\rIHDR"), data):
        pos = match.start() + len(PNG)
        while pos + 12 <= len(data):
            length = struct.unpack_from(">I", data, pos)[0]
            kind = data[pos + 4:pos + 8]
            pos += length + 12
            if pos > len(data):
                break
            if kind == b"IEND":
                if length == 0:
                    yield sha(memoryview(data)[match.start():pos])
                break


def contains_jpeg(data):
    # Walk JPEG marker segments to a frame header. Machine code and image
    # decoders can contain SOI alone.
    for match in re.finditer(re.escape(JPEG), data):
        pos = match.start() + 2
        while pos + 4 <= len(data) and data[pos] == 0xff:
            marker = data[pos + 1]
            if marker == 0xff:
                pos += 1
                continue
            length = struct.unpack_from(">H", data, pos + 2)[0]
            if length < 2 or pos + 2 + length > len(data):
                break
            if marker in (0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7,
                          0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf):
                if length >= 11 and length == 8 + 3 * data[pos + 9]:
                    return True
                break
            if marker not in (0xc4, 0xcc, 0xdb, 0xdd, 0xfe) and not 0xe0 <= marker <= 0xef:
                break
            pos += length + 2
    return False


def check_binary(path, allowed):
    data = path.read_bytes()
    embedded = set(png_hashes(data))
    if embedded - allowed or contains_jpeg(data):
        raise ValueError(f"Unapproved embedded artwork in {path.name}")
    # The cache reader contains its own magic. Actual recipe-1 records also
    # carry the SHA-256 of the 44 RGBA8 thumbnails after the 73-byte header.
    for match in re.finditer(CACHE + b"\x01", data):
        start = match.end() + 64
        end = start + 44 * 64 * 64 * 4
        if end <= len(data) and hashlib.sha256(memoryview(data)[start:end]).digest() == data[start - 32:start]:
            raise ValueError(f"Embedded player thumbnail cache in {path.name}")
    return embedded


def is_link(path):
    attrs = path.lstat()
    return stat.S_ISLNK(attrs.st_mode) or bool(
        getattr(attrs, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    )


def dotnet_binaries(directory, app, windows):
    manifest = directory / f"{app}.deps.json"
    if is_link(directory) or is_link(manifest):
        raise ValueError(f"Linked .NET package manifest: {manifest}")
    deps = json.loads(manifest.read_bytes())
    target = deps["targets"][deps["runtimeTarget"]["name"]]
    extension = ".exe" if windows else ""
    names = {app + extension, "createdump" + extension}
    for package in target.values():
        for section in ("runtime", "native", "resources", "runtimeTargets"):
            for asset, metadata in package.get(section, {}).items():
                destination = PurePosixPath(metadata.get("locale", "")) / PurePosixPath(asset).name
                names.add(destination.as_posix())
    return names


def is_wpf_satellite(file, relative, binaries):
    # WindowsDesktop's localized DLLs are deployed by the framework pack,
    # which declares the parent assembly in deps.json but omits its satellites.
    if len(relative.parts) != 2 or not re.fullmatch(r"[a-z]{2,3}(?:-[a-zA-Z0-9]{2,8})*", relative.parts[0]):
        return False
    suffix = ".resources.dll"
    if not file.name.endswith(suffix) or file.name[:-len(suffix)] + ".dll" not in binaries:
        return False
    with file.open("rb") as handle:
        header = handle.read(64)
        if len(header) != 64 or header[:2] != b"MZ":
            return False
        handle.seek(struct.unpack_from("<I", header, 60)[0])
        coff = handle.read(24)
    return len(coff) == 24 and coff.startswith(b"PE\0\0") and bool(struct.unpack_from("<H", coff, 22)[0] & 0x2000)


def check_tree(root, replacing_zip=None, binaries=None, legacy=False):
    if is_link(root):
        raise ValueError(f"Package directory is a link: {root}")
    def fail_walk(error):
        raise error

    for directory, folders, files in os.walk(root, onerror=fail_walk):
        parent = Path(directory)
        for name in folders + files:
            if is_link(parent / name):
                raise ValueError(f"Package contains a link: {parent / name}")
        for folder in folders:
            if folder.lower() in LOCAL_DIRS:
                raise ValueError(f"Package contains a local artwork directory: {parent / folder}")
        for name in files:
            file = parent / name
            if file == replacing_zip:
                continue
            if file.suffix.lower() in MEDIA or name.lower() == "block-thumbnails.bin":
                raise ValueError(f"Loose artwork, game content or archive in package: {file}")
            with file.open("rb") as handle:
                head = handle.read(16)
            is_binary = head.startswith((b"MZ", b"\x7fELF")) or file.suffix.lower() in {
                ".exe", ".dll", ".so", ".bat", ".cmd", ".ps1", ".sh",
            }
            if is_binary and binaries is not None:
                relative = file.relative_to(root)
                if relative.as_posix() not in binaries and not (legacy and is_wpf_satellite(file, relative, binaries)):
                    raise ValueError(f"Unexpected executable or library in package: {file}")
            if head.startswith((PNG, JPEG, CACHE, b"XNB", b"DDS ", b"GIF87a",
                                b"GIF89a", b"WBND", b"SDBK", b"XGSF")) or (
                head[:4] == b"RIFF" and head[8:12] in (b"WEBP", b"WAVE")
            ):
                raise ValueError(f"Game content or media file with unexpected extension: {file}")


def audit(root, legacy=False, replacing_zip=None):
    if not root.is_dir() or is_link(root):
        raise ValueError(f"Package directory missing or linked: {root}")
    frames = brand_frames()
    allowed = frames | {WINDOW_PNG, EFRAME_PNG}
    if legacy:
        launcher = root / "CMLauncher.exe"
        binaries = dotnet_binaries(root, "CMLauncher", True)
        downloader = root / "depot-downloader"
        if downloader.exists():
            names = {"DepotDownloader.exe"}
            if (downloader / "DepotDownloader.deps.json").is_file():
                names = dotnet_binaries(downloader, "DepotDownloader", True)
            binaries.update("depot-downloader/" + name for name in names)
        check_tree(root, replacing_zip, binaries, legacy=True)
        check_binary(root / "CMLauncher.dll", allowed)
    else:
        launcher = root / ("cmlauncher.exe" if (root / "cmlauncher.exe").is_file() else "cmlauncher")
        top = {launcher.name, "README.md", "THIRD-PARTY.md", "VALIDATION.md", "steam-helper", "third-party-rust"}
        extras = {item.name for item in root.iterdir()} - top
        if extras:
            raise ValueError(f"Unexpected native package entries: {', '.join(sorted(extras))}")
        windows = launcher.suffix == ".exe"
        helper = dotnet_binaries(root / "steam-helper", "SteamHelper", windows)
        check_tree(root, binaries={launcher.name} | {"steam-helper/" + name for name in helper})
        check_binary(root / "steam-helper" / ("SteamHelper.exe" if windows else "SteamHelper"), allowed)
        check_binary(root / "steam-helper/SteamHelper.dll", allowed)
        allowed.update(REDUX_ART)
    embedded = check_binary(launcher, allowed)
    required = frames if launcher.suffix == ".exe" else {WINDOW_PNG}
    if not legacy:
        required = required | REDUX_ART
    if not required.issubset(embedded):
        raise ValueError(f"{launcher.name} is missing the reviewed CMLauncher branding")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--legacy", action="store_true")
    parser.add_argument("--replacing-zip", help="Existing top-level WPF ZIP being replaced")
    args = parser.parse_args()
    root = args.package.absolute()
    archive = None
    if args.replacing_zip:
        if not args.legacy or Path(args.replacing_zip).name != args.replacing_zip or not args.replacing_zip.lower().endswith(".zip"):
            parser.error("--replacing-zip requires a top-level legacy ZIP filename")
        archive = root / args.replacing_zip
    try:
        audit(root, args.legacy, archive)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        parser.exit(1, f"Artwork audit failed: {exc}\n")
    print(f"Artwork audit passed: {root}")


if __name__ == "__main__":
    main()
