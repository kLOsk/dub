#!/bin/sh
# Builds dub.wasm next to the page.
set -e
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown --target-dir "${CARGO_TARGET_DIR:-../../target/site-siren}"
cp "${CARGO_TARGET_DIR:-../../target/site-siren}/wasm32-unknown-unknown/release/dub_site_siren.wasm" ../dub.wasm
