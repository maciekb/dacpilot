#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
if ! command -v cargo >/dev/null 2>&1 && [[ -x /opt/homebrew/opt/rustup/bin/cargo ]]; then
  export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
fi

set -x
cargo fmt --all -- --check
pnpm --dir app test
pnpm --dir app build
cargo test --workspace
cargo build --workspace
cargo clippy --workspace --all-targets -- -D warnings
