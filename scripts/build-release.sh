#!/usr/bin/env bash
# Cross-platform release build helper (run on appropriate hosts/CI).
set -euo pipefail
cd "$(dirname "$0")/.."

# Keep developer/runner home and checkout paths out of panic-location strings.
task_workspace_path="$(pwd -P)"
task_cargo_path="${CARGO_HOME:-${HOME}/.cargo}"
task_user_path="$(dirname "$task_cargo_path")"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${task_workspace_path}=workspace --remap-path-prefix=${task_user_path}=user"

if [[ $# -eq 0 ]]; then
  cargo build --locked --release -p agent-mobile-cli --bin agent-mobile
  echo "Built host release under target/release"
  exit 0
fi

for target in "$@"; do
  rustup target add "$target"
  cargo build --locked --release -p agent-mobile-cli --bin agent-mobile --target "$target"
  echo "Built $target under target/$target/release"
done
