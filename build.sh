#!/bin/sh
set -e
cd "$(dirname "$0")"
command -v cargo >/dev/null || { echo "Install Rust first: https://rustup.rs"; exit 1; }
cargo build --release
echo "Built: $(pwd)/target/release/kernel-hero"
