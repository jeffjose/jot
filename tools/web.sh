#!/bin/bash
# jot for the browser (web/), built and packed where build.rs takes it into
# jot itself: run before `cargo build` when what the browser runs changed.
# Needs Rust's wasm32-wasip1-threads (rustup target add), and Zig, as jot.
set -euo pipefail
cd "$(dirname "$0")/.."
# Memory: as web/page/page.js makes it, in pages of 64 KB.
export CARGO_TARGET_WASM32_WASIP1_THREADS_RUSTFLAGS="-Ctarget-feature=+simd128 -Clink-arg=--initial-memory=67108864 -Clink-arg=--max-memory=2147483648 -Clink-arg=-zstack-size=4194304 -Cstrip=symbols"
cargo build --release --target wasm32-wasip1-threads "$@"
mkdir -p target/web
gzip -9 -n -c target/wasm32-wasip1-threads/release/jot.wasm > target/web/jot.wasm.gz.part
mv target/web/jot.wasm.gz.part target/web/jot.wasm.gz
ls -l target/web/jot.wasm.gz | awk '{printf "jot.wasm.gz: %.1f MB\n", $5 / 1e6}'
