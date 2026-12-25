#!/usr/bin/env bash
# Checks what the build needs and prints the exact fix for each missing piece.
set -uo pipefail

failed=0
ok() { printf '  ok    %-12s %s\n' "$1" "$2"; }
note() { printf '  note  %-12s %s\n' "$1" "$2"; }
bad() {
  printf '  FAIL  %-12s %s\n        fix: %s\n' "$1" "$2" "$3"
  failed=1
}
at_least() { [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -1)" == "$2" ]]; }

check_system() {
  local version
  version="$(sw_vers -productVersion)"
  if at_least "$version" 15.0; then ok macOS "$version"; else bad macOS "$version" "update to macOS 15 or later"; fi
  if [[ "$(sysctl -in sysctl.proc_translated)" == 1 ]]; then
    bad cpu "Rosetta" "turn off 'Open using Rosetta' for the terminal"
  else
    ok cpu "$(uname -m)"
  fi
  at_least "$version" 26.0 || note Skydive "needs macOS 26 or later; mirroring and touch do not"
}

check_swift() {
  local version
  version="$(swift --version 2>/dev/null | sed -n 's/.*Swift version \([0-9.]*\).*/\1/p' | head -1)"
  if [[ -n "$version" ]] && at_least "$version" 6.0; then
    ok swift "$version"
  else
    bad swift "${version:-not found}, 6.0 or later needed" "xcode-select --install"
  fi
  "$(dirname "$0")/xcode-dir.sh" >/dev/null 2>&1 || note Xcode "not found; only 'make test-swift' needs it"
}

check_rust() {
  local version
  version="$(cargo --version 2>/dev/null | awk '{print $2}')"
  if [[ -n "$version" ]] && at_least "$version" 1.95; then
    ok rust "$version"
  elif [[ -n "$version" ]] && command -v rustup >/dev/null; then
    bad rust "$version, 1.95 or later needed" "rustup update stable"
  elif [[ -x "$HOME/.cargo/bin/cargo" && -z "$version" ]]; then
    bad rust "installed but not on PATH" '. "$HOME/.cargo/env"'
  else
    bad rust "${version:-not found}, 1.95 or later needed" "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  fi
}

check_opus() {
  if ! command -v pkg-config >/dev/null; then
    bad pkg-config "not found" "brew install pkgconf"
    return
  fi
  ok pkg-config "$(pkg-config --version)"
  if ! pkg-config --exists opus; then
    bad opus "not found by pkg-config" "brew install opus"
    return
  fi
  # The helper links it statically, so the app needs no dylib.
  local archive
  archive="$(pkg-config --variable=libdir opus)/libopus.a"
  if [[ -f "$archive" ]]; then
    ok opus "$(pkg-config --modversion opus)"
  else
    bad opus "static library missing" "brew reinstall opus"
  fi
}

echo "Build requirements"
check_system
check_swift
check_rust
check_opus
if [[ $failed -ne 0 ]]; then
  command -v brew >/dev/null || echo "Homebrew is not on PATH. If it is not installed: https://brew.sh"
  exit 1
fi
