#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../rust"
cargo build --locked --release -p dvm-bindings --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir ../js/src/wasm --out-name core target/wasm32-unknown-unknown/release/_dvm.wasm
