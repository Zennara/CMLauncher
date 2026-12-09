#!/usr/bin/env bash
set -euo pipefail
if (( $# < 2 || $# > 3 )); then
    echo 'Usage: build.sh NEW_OUTPUT_DIRECTORY BUILD_CACHE_DIRECTORY [UPDATE_ARCHIVE_DIRECTORY]' >&2
    exit 2
fi
native_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
repo_root="$(dirname -- "$native_root")"
output="$(realpath -m -- "$1")"
artifacts="$(realpath -m -- "$2")"
if [[ -e "$output" ]]; then
    echo 'Output directory must be new. Existing packages are never overwritten.' >&2
    exit 2
fi
if [[ $# == 3 ]]; then
    export CMLAUNCHER_RELEASE_BUILD=1
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$artifacts/rust}"
cargo build --locked --release --manifest-path "$native_root/Cargo.toml" -p cmlauncher
mkdir -p -- "$output"
cp -- "$CARGO_TARGET_DIR/release/cmlauncher" "$output/"
dotnet publish "$repo_root/src/SteamHelper/SteamHelper.csproj" -c Release -r linux-x64 --self-contained true --artifacts-path "$artifacts/dotnet" -o "$output/steam-helper"
chmod +x -- "$output/cmlauncher" "$output/steam-helper/SteamHelper"
cp -- "$native_root/README.md" "$native_root/THIRD-PARTY.md" "$native_root/VALIDATION.md" "$output/"
python3 "$native_root/scripts/collect-licenses.py" "$output/third-party-rust" --target x86_64-unknown-linux-gnu
python3 "$native_root/scripts/audit_artwork.py" "$output"
if [[ $# == 3 ]]; then
    python3 "$native_root/scripts/package-update.py" "$output" linux-x64 "$3"
fi
echo "Built $output. Add cmlauncher as a non-Steam game with --fullscreen for Gaming Mode."
