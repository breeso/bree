#!/usr/bin/env bash
# Install the Luau release Bree is pinned to (luau, luau-analyze) into .tools/luau.
# The checksums below are of the official release assets from
# https://github.com/luau-lang/luau/releases/tag/0.748
#
#   bash scripts/install-luau.sh            # prints the luau-analyze path
#   export BREE_LUAU_ANALYZE="$(bash scripts/install-luau.sh)"
set -euo pipefail

VERSION="0.748"
DEST="${BREE_TOOLS_DIR:-$(cd "$(dirname "$0")/.." && pwd)/.tools}/luau-${VERSION}"

case "$(uname -s)" in
  Linux*)  ASSET="luau-ubuntu.zip";  SHA="e6905c04dbccaeff54ca4986b0017f125db5aa301bcb34d0446355cbfee5bc83"; EXE="" ;;
  Darwin*) ASSET="luau-macos.zip";   SHA="1f9f958573901cf24c2149124ace9322d5ec590e041f12833176a940888c399f"; EXE="" ;;
  MINGW*|MSYS*|CYGWIN*) ASSET="luau-windows.zip"; SHA="072b06454fb0fa5c355a6aaae361a01c4d35d120a37d0fe4fd1a880a9ffebeab"; EXE=".exe" ;;
  *) echo "unsupported platform: $(uname -s)" >&2; exit 1 ;;
esac

if [ ! -x "${DEST}/luau-analyze${EXE}" ]; then
  mkdir -p "${DEST}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL -o "${tmp}/${ASSET}" "https://github.com/luau-lang/luau/releases/download/${VERSION}/${ASSET}"
  actual="$( (sha256sum "${tmp}/${ASSET}" 2>/dev/null || shasum -a 256 "${tmp}/${ASSET}") | cut -d' ' -f1)"
  if [ "${actual}" != "${SHA}" ]; then
    echo "checksum mismatch for ${ASSET}: expected ${SHA}, got ${actual}" >&2
    exit 1
  fi
  unzip -q -o "${tmp}/${ASSET}" -d "${DEST}"
  chmod +x "${DEST}"/luau* 2>/dev/null || true
fi

echo "${DEST}/luau-analyze${EXE}"
