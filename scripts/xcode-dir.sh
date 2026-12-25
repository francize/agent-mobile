#!/usr/bin/env bash
# Prints a developer directory that has XCTest. Command Line Tools do not ship it.
set -euo pipefail

candidates=("${DEVELOPER_DIR:-}" "$(xcode-select -p 2>/dev/null || true)")
while IFS= read -r app; do
  candidates+=("$app/Contents/Developer")
done < <(ls -d /Applications/Xcode*.app 2>/dev/null | sort -rV)

for dir in "${candidates[@]}"; do
  if [[ -n "$dir" && -d "$dir/Platforms/MacOSX.platform/Developer/Library/Frameworks/XCTest.framework" ]]; then
    echo "$dir"
    exit 0
  fi
done
echo "swift test needs Xcode 16 or later. Install it, or set DEVELOPER_DIR to its Contents/Developer." >&2
exit 1
