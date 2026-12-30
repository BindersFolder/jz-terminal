#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
out=../../target/welcome-wasm
RUSTFLAGS="-C target-feature=+simd128" cargo build --release --locked -p jz-welcome-web --target wasm32-unknown-unknown --target-dir "$out"
install -m 644 "$out/wasm32-unknown-unknown/release/jz_welcome_web.wasm" ../../screen/public/welcome.wasm
ls -l ../../screen/public/welcome.wasm
