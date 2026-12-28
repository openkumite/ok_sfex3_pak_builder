#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo fmt --all --check
sh build_logic.sh
cargo clippy --locked --workspace --all-targets --release -- -D warnings
# (alone, as the pak's logic is built: without the translator, with the engine's side)
cargo clippy --locked -p sfex3_pak --all-targets --release -- -D warnings
cargo test --locked --workspace --release
cargo test --locked -p sfex3_pak --release
