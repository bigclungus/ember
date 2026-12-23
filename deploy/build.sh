#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

rm -rf build/web build/deploy
tsc
cargo build --locked --manifest-path web/Cargo.toml --target wasm32-unknown-unknown --release
cp "${CARGO_TARGET_DIR:-target}"/wasm32-unknown-unknown/release/ember_cpu_web.wasm build/web/

# Stage only runtime files. Tests import these same compiled modules.
mkdir -p dist
modules=(github.js value.js types.js toolchain.js analysis.js syntax.js language.js compiler.js studio.js app.js debugger.js assembler.js program-storage.js cpu.js ember_cpu_web.wasm)
cp deploy/start deploy/app-index.json build/deploy/server.mjs web/{index.html,style.css} "${modules[@]/#/build/web/}" dist/
node build/deploy/stamp.mjs dist/{index.html,style.css} "${modules[@]/#/dist/}"
