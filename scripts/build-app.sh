#!/usr/bin/env bash
# Builds and signs dist/AgentMobile.app. Command Line Tools are enough, Xcode is not needed.
#
# usage: scripts/build-app.sh [arm64|x86_64]
#
# With an architecture the app goes to dist/<architecture>/. Building for the other one also
# needs cmake, because Homebrew has libopus only for this Mac, and its Rust target.
#
# AGENT_MOBILE_SIGN_IDENTITY  codesign identity. Default "-" (ad-hoc).
set -euo pipefail
cd "$(dirname "$0")/.."

root="$(pwd -P)"
identity="${AGENT_MOBILE_SIGN_IDENTITY:--}"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
arch="${1:-$(uname -m)}"
target="${arch/#arm64/aarch64}-apple-darwin"
out="dist${1:+/$1}"
app="$out/AgentMobile.app"
stage="$out/.staging/AgentMobile.app"
contents="$stage/Contents"
main="$contents/MacOS/AgentMobile"
helper="$contents/Helpers/mirror-helper"
# What an outside agent runs. It has only the mcp command, see crates/agent-mobile-cli/src/bundled.rs.
tool="$contents/Helpers/agent-mobile"

export MACOSX_DEPLOYMENT_TARGET=15.0

fail() {
  echo "build-app: $*" >&2
  exit 1
}

check_arch() {
  [[ "$arch" == arm64 || "$arch" == x86_64 ]] || fail "unknown architecture $arch"
  [[ "$arch" != "$(uname -m)" ]] || return 0
  command -v cmake >/dev/null || fail "cmake not found. fix: brew install cmake"
  [[ -d "$(rustc --print sysroot)/lib/rustlib/$target" ]] || fail "no Rust for $target. fix: rustup target add $target"
  # The CMake files inside audiopus_sys are older than CMake 4 accepts.
  export CMAKE_POLICY_VERSION_MINIMUM=3.5
  # Its assertions name the C file. Without this they would carry the path of this machine.
  export "CFLAGS_${target//-/_}=-ffile-prefix-map=${CARGO_HOME:-${HOME}/.cargo}=cargo"
}

build_helpers() {
  # The separator is 0x1f, so paths with spaces work. The last matching prefix wins.
  local flags="--remap-path-prefix=${HOME}=user"
  flags+=$'\x1f'"--remap-path-prefix=${CARGO_HOME:-${HOME}/.cargo}=cargo"
  flags+=$'\x1f'"--remap-path-prefix=${root}=workspace"
  CARGO_ENCODED_RUSTFLAGS="$flags" cargo build --release --locked --target "$target" \
    -p mirror-helper -p agent-mobile-cli --bin mirror-helper --bin agent-mobile-mcp
}

# ConciseMagicFile keeps absolute source paths out of fatalError and friends.
swift_app() {
  swift build --package-path app -c release --arch "$arch" --product AgentMobile \
    -Xswiftc -enable-upcoming-feature -Xswiftc ConciseMagicFile "$@"
}

assemble() {
  local products="$1" built="${CARGO_TARGET_DIR:-target}/$target/release"
  rm -rf "$stage"
  mkdir -p "$contents/MacOS" "$contents/Helpers" "$contents/Resources"
  cp "$products/AgentMobile" "$main"
  cp "$built/mirror-helper" "$helper"
  cp "$built/agent-mobile-mcp" "$tool"
  # Not next to Contents, where Bundle.module looks: codesign rejects files in the bundle root.
  cp -R "$products/AgentMobile_AgentMobile.bundle" "$contents/Resources/"
  cp -R app/Support/en.lproj app/Support/zh-Hans.lproj app/Support/AppIcon.icns "$contents/Resources/"
  cp LICENSE LICENSING.md NOTICE.md "$contents/Resources/"
  scripts/third-party-licenses.py mirror-helper agent-mobile-cli "$target" \
    >"$contents/Resources/THIRD-PARTY-LICENSES.txt"
  sed "s/__VERSION__/${version}/g" app/Support/Info.plist >"$contents/Info.plist"
  strip -Sx "$main" "$helper" "$tool"
  xattr -cr "$stage"
}

sign() {
  local options=(--force --sign "$identity")
  [[ "$identity" == "-" ]] || options+=(--options runtime)
  # Before the entitlements: it needs neither the camera nor the microphone.
  codesign "${options[@]}" --identifier dev.francize.agentmobile.mcp "$tool"
  [[ "$identity" == "-" ]] || options+=(--entitlements app/Support/AgentMobile.entitlements)
  codesign "${options[@]}" --identifier dev.francize.agentmobile.helper "$helper"
  codesign "${options[@]}" "$stage"
}

verify() {
  local binary
  codesign --verify --strict --deep "$stage" || fail "signature does not verify"
  for binary in "$main" "$helper" "$tool"; do
    [[ "$(lipo -archs "$binary")" == "$arch" ]] || fail "$(basename "$binary") is not built for $arch"
    if otool -L "$binary" | grep -E '/opt/homebrew|/usr/local'; then
      fail "$(basename "$binary") links a library that other Macs do not have"
    fi
    if grep -aqF -e "$HOME" -e "$root" "$binary"; then
      fail "$(basename "$binary") contains paths of this machine"
    fi
  done
  "$helper" --version >/dev/null || fail "the helper does not start"
  # An agent is told to restart when its version is not the one of the app.
  [[ "$("$tool" --version)" == "agent-mobile $version" ]] || fail "agent-mobile does not start as version $version"
}

[[ -n "$version" ]] || fail "no version in Cargo.toml"
check_arch
build_helpers
swift_app
assemble "$(swift_app --show-bin-path)"
sign
verify

# Replace the old app only after every check passed.
rm -rf "$app"
mv "$stage" "$app"
rmdir "$out/.staging"
echo "Built $app $version ($arch, signed with $identity)"
