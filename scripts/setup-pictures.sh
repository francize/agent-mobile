#!/usr/bin/env bash
# Draws the pictures of docs/iphone-setup.md again. They show the app with a simulated iPhone, never a real one.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v cwebp >/dev/null || { echo "cwebp is missing: brew install webp" >&2; exit 1; }
out=docs/media/setup
shots="$(mktemp -d)"
trap 'rm -rf "$shots"' EXIT

DEVELOPER_DIR="$(scripts/xcode-dir.sh)" SHOTS="$shots" TEST_LANG=zh-Hans \
  swift test --package-path app --scratch-path app/.build/test --filter VisualTests/testIPhoneSetup

mkdir -p "$out"
# The header and the banner. The simulated phone below them does not look like iOS.
for picture in 4-developer-mode:292 5-image:276 5-image-downloading:292 5-image-installing:244; do
  name="${picture%:*}"
  cwebp -quiet -q 90 -crop 440 0 1200 "${picture#*:}" "$shots/setup-$name.png" -o "$out/$name.webp"
done
for name in 1-trust 2-trust-waiting 3-camera 3-camera-denied 5-image-ask 6-ready; do
  cwebp -quiet -q 90 "$shots/setup-$name.png" -o "$out/$name.webp"
done
ls -l "$out"
