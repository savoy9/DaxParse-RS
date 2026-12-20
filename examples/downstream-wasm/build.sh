#!/bin/sh
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^wasm-bindgen = "=\([^"]*\)".*/\1/p' Cargo.toml)
if ! command -v wasm-bindgen >/dev/null || [ "$(wasm-bindgen --version)" != "wasm-bindgen $version" ]; then
    echo "Run: cargo install wasm-bindgen-cli --version '=$version' --locked --bin wasm-bindgen" >&2
    exit 1
fi
cargo build --release --locked --target wasm32-unknown-unknown
wasm-bindgen --target nodejs --out-dir pkg \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/downstream_wasm.wasm"
