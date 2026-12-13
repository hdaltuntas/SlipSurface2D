#!/usr/bin/env sh
# Build and package SlipSurface2D on Linux or macOS.
#
# Usage (from the repository root):
#   ./release/build.sh
#
# Output: release/artifacts/v<version>/<platform>/

set -eu

repo_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo_root"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [ -z "$version" ]; then
    echo "Could not read the workspace version from Cargo.toml." >&2
    exit 1
fi

case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) os=$(uname -s | tr '[:upper:]' '[:lower:]') ;;
esac
case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    arm64|aarch64) arch=arm64 ;;
    *) arch=$(uname -m) ;;
esac
platform="$os-$arch"
out_dir="release/artifacts/v$version/$platform"

echo "Building SlipSurface2D $version for $platform..."
cargo build --release -p ss2d-ui --bin slipsurface2d
cargo build --release -p ss2d-cli --bin slipsurface2d-cli

mkdir -p "$out_dir"
gui="$out_dir/slipsurface2d-$platform"
cli="$out_dir/slipsurface2d-cli-$platform"
cp target/release/slipsurface2d "$gui"
cp target/release/slipsurface2d-cli "$cli"
chmod +x "$gui" "$cli"

if command -v sha256sum >/dev/null 2>&1; then
    (cd "$out_dir" && sha256sum "$(basename "$gui")" "$(basename "$cli")" > SHA256SUMS.txt)
else
    (cd "$out_dir" && shasum -a 256 "$(basename "$gui")" "$(basename "$cli")" > SHA256SUMS.txt)
fi

archive="release/artifacts/v$version/slipsurface2d-$platform.tar.gz"
tar -czf "$archive" -C "$out_dir" "$(basename "$gui")" "$(basename "$cli")" SHA256SUMS.txt

echo
echo "Staged files: $out_dir"
echo "Archive:      $archive"
