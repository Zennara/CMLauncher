"""Create a platform-specific native CMLauncher release asset from a completed build."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("platform", choices=("windows-x64", "linux-x64"))
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    package = args.package.resolve(strict=True)
    destination = args.destination.resolve()
    if destination == package or destination.is_relative_to(package):
        parser.error("The release directory must be outside the package.")
    subprocess.run([sys.executable, str(Path(__file__).with_name("audit_artwork.py")), str(package)], check=True)
    suffix = ".exe" if args.platform == "windows-x64" else ""
    launcher = package / ("cmlauncher" + suffix)
    helper = package / "steam-helper" / ("SteamHelper" + suffix)
    if not launcher.is_file() or not helper.is_file():
        parser.error(f"Missing {args.platform} launcher or Steam helper.")
    version = (Path(__file__).resolve().parents[1] / "VERSION").read_text().strip()
    actual = subprocess.check_output([str(launcher), "--cmlauncher-bundle-version"], text=True, timeout=30).strip()
    if actual != version:
        parser.error(f"Package executable reports {actual!r}, expected {version!r}.")
    destination.mkdir(parents=True, exist_ok=True)
    target = destination / f"cmlauncher-native-{args.platform}.tar.gz"
    # Publish only complete archives. An existing release asset is never overwritten.
    with tempfile.TemporaryDirectory(dir=destination) as work:
        archive = Path(work) / target.name
        with tarfile.open(archive, "w:gz", compresslevel=6, format=tarfile.PAX_FORMAT) as out:
            for path in sorted(package.rglob("*")):
                if path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction()):
                    raise ValueError(f"Unexpected link: {path}")
                if path.is_file():
                    out.add(path, arcname=path.relative_to(package).as_posix(), recursive=False)
        os.link(archive, target)
    print(f"Built {target} for GitHub release v{version}.")


if __name__ == "__main__":
    main()
