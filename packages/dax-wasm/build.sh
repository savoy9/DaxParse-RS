#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^wasm-bindgen = "=\([^"]*\)".*/\1/p' crates/dax-wasm/Cargo.toml)
if ! command -v wasm-bindgen >/dev/null || [ "$(wasm-bindgen --version)" != "wasm-bindgen $version" ]; then
    echo "Run: cargo install wasm-bindgen-cli --version '=$version' --locked --bin wasm-bindgen" >&2
    exit 1
fi
cargo build --locked --profile wasm-release -p dax-wasm --target wasm32-unknown-unknown
pkg=packages/dax-wasm/pkg
wasm-bindgen --target web --out-dir "$pkg" --out-name dax_wasm \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm-release/dax_wasm.wasm"
if command -v wasm-opt >/dev/null; then
    wasm-opt -O3 --converge --merge-similar-functions --one-caller-inline-max-function-size=80 \
        --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
        --enable-reference-types --enable-multivalue "$pkg/dax_wasm_bg.wasm" -o "$pkg/optimized.wasm"
    mv "$pkg/optimized.wasm" "$pkg/dax_wasm_bg.wasm"
else
    echo 'wasm-opt not found; using wasm-bindgen output' >&2
fi
tsc -p packages/dax-wasm
cp LICENSE packages/dax-wasm/LICENSE
