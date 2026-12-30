#!/bin/sh
# Build the macOS launcher from tracked text only. Normalize ZIP metadata.
set -eu
cd "$(dirname "$0")/.."
mkdir -p dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp mcpb/manifest.json mcpb/launch.sh LICENSE LICENSING.md "$work/"
chmod 644 "$work"/manifest.json "$work"/LICENSE "$work"/LICENSING.md
chmod 755 "$work"/launch.sh
export TZ=UTC
touch -t 200001010000 "$work"/*
(cd "$work" && zip -X -0 -q launcher.zip manifest.json launch.sh LICENSE LICENSING.md)
mv "$work/launcher.zip" dist/agent-mobile.mcpb
shasum -a 256 dist/agent-mobile.mcpb
