#!/bin/sh
# Fetches the pdfium library (the PDF renderer of the `render_document_page` tool) for this machine's platform into the
# folder given as the first argument, from the prebuilt releases of github.com/bblanchon/pdfium-binaries at a pinned
# version. pdfium is BSD-3-Clause and Apache-2.0: its LICENSE and licenses/ folder are kept beside the library.
# Does nothing when the library is already there. Works with the shell of Git for Windows, Linux and macOS.
set -eu

# The release the code was checked against (pdfium 160.0.8179, pdfium-render 0.9.6).
TAG="chromium%2F8179"
DEST="${1:?usage: fetch-pdfium.sh <destination folder>}"

case "$(uname -s)" in
  Linux*) os=linux ;;
  Darwin*) os=mac ;;
  MINGW* | MSYS* | CYGWIN* | Windows*) os=win ;;
  *) echo "fetch-pdfium: unknown system $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64 | AMD64) arch=x64 ;;
  aarch64 | arm64) arch=arm64 ;;
  *) echo "fetch-pdfium: unknown processor $(uname -m)" >&2; exit 1 ;;
esac
case "$os" in
  win) library="pdfium.dll"; inside="bin/pdfium.dll" ;;
  mac) library="libpdfium.dylib"; inside="lib/libpdfium.dylib" ;;
  *) library="libpdfium.so"; inside="lib/libpdfium.so" ;;
esac

if [ -f "$DEST/$library" ]; then
  echo "fetch-pdfium: $DEST/$library is already there"
  exit 0
fi

archive="pdfium-$os-$arch.tgz"
url="https://github.com/bblanchon/pdfium-binaries/releases/download/$TAG/$archive"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
echo "fetch-pdfium: $url"
curl -fsSL -o "$work/$archive" "$url"
tar -xzf "$work/$archive" -C "$work"
mkdir -p "$DEST"
cp "$work/$inside" "$DEST/$library"
cp "$work/LICENSE" "$DEST/LICENSE"
[ -d "$work/licenses" ] && cp -R "$work/licenses" "$DEST/licenses"
echo "fetch-pdfium: $DEST/$library"
