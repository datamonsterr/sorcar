#!/usr/bin/env bash
# Installs the pinned dist (cargo-dist) release after checking its published sha256.
# Used by release.yml and release-dry-run.yml instead of dist's `curl | sh` installer.
# DIST_VERSION must equal `cargo-dist-version` in dist-workspace.toml
# (`cargo xtask release-check --config` fails otherwise). Refresh the hashes from
# https://github.com/axodotdev/cargo-dist/releases/download/v${DIST_VERSION}/sha256.sum
set -euo pipefail

DIST_VERSION="0.34.0"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) archive=cargo-dist-x86_64-unknown-linux-gnu.tar.xz; sha256=7fee44ff3ff71ed0064b32d4ec62fee6b58bd37c5887b12a86aedddc5af0c7b5 ;;
  Linux-aarch64) archive=cargo-dist-aarch64-unknown-linux-gnu.tar.xz; sha256=58efb33edf01342875bfd0c3ce2befa9d73075579ca1b3e5dd75b98c88f92e83 ;;
  Darwin-x86_64) archive=cargo-dist-x86_64-apple-darwin.tar.xz; sha256=6aa89bb1e7c18f51ae8b148ce2fc6ab00ac46ed8173d4f2ed9afa12101218773 ;;
  Darwin-arm64) archive=cargo-dist-aarch64-apple-darwin.tar.xz; sha256=d1eec30e63eed23e5a5bd48fe96eae314799811bffca254ec1d2264638ba1890 ;;
  MINGW*-x86_64 | MSYS*-x86_64) archive=cargo-dist-x86_64-pc-windows-msvc.zip; sha256=7bb53fbc998321f77a3bbb044084a52747c8ed041cf6d6a604802aa57b9c80c6 ;;
  *)
    echo "install-dist: unsupported host $(uname -s)-$(uname -m)" >&2
    exit 1
    ;;
esac

tmpdir="${RUNNER_TEMP:-$(mktemp -d)}/install-dist"
mkdir -p "$tmpdir"
archive_path="$tmpdir/$archive"

curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$archive_path" \
  "https://github.com/axodotdev/cargo-dist/releases/download/v${DIST_VERSION}/${archive}"

if command -v sha256sum > /dev/null 2>&1; then
  printf '%s  %s\n' "$sha256" "$archive_path" | sha256sum -c -
else
  printf '%s  %s\n' "$sha256" "$archive_path" | shasum -a 256 -c -
fi

mkdir -p "$HOME/.cargo/bin"
case "$archive" in
  *.zip)
    # Windows zips hold dist.exe at their root.
    powershell.exe -NoProfile -Command \
      "Expand-Archive -Force -Path '$(cygpath -w "$archive_path")' -DestinationPath '$(cygpath -w "$tmpdir")'"
    install -m 755 "$tmpdir/dist.exe" "$HOME/.cargo/bin/dist.exe"
    ;;
  *)
    tar -xJf "$archive_path" -C "$tmpdir"
    install -m 755 "$tmpdir/${archive%.tar.xz}/dist" "$HOME/.cargo/bin/dist"
    ;;
esac

if [ -n "${GITHUB_PATH:-}" ]; then
  printf '%s\n' "$HOME/.cargo/bin" >> "$GITHUB_PATH"
fi
"$HOME/.cargo/bin/dist" --version
