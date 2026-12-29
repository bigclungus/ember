#!/usr/bin/env bash
# Run after staging the shared compiler and browser tools in deploy/build.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/node_modules/.bin:$PATH"
test -s dist/ember_cpu_web.wasm
[[ $(wasm-bindgen --version) == "wasm-bindgen 0.2.130" ]] || { echo 'Install wasm-bindgen-cli 0.2.130'; exit 1; }
cargo build --locked --manifest-path next/Cargo.toml --target wasm32-unknown-unknown --release
mkdir -p build
out=$(mktemp -d build/next.XXXXXX)
trap 'rm -rf -- "$out"' EXIT
wasm-bindgen --target web --no-typescript --out-dir "$out" "${CARGO_TARGET_DIR:-next/target}/wasm32-unknown-unknown/release/ember_next.wasm"
node next/bundle.mjs "$out"
cp dist/ember_cpu_web.wasm ide/assets/ember.png "$out"
cp next/fonts/LICENSE "$out/font-license.txt"
node --input-type=module - "$out" <<'JS'
import {brotliCompressSync,constants} from 'node:zlib';
import {readFileSync,writeFileSync,readdirSync} from 'node:fs';
import {createHash} from 'node:crypto';
const out = process.argv[2]+'/';
// Match the document to the GPUI window before Wasm (or even JS) loads.
const bar = readFileSync('ide/src/ui.rs','utf8').match(/^const BAR: u32 = 0x([0-9a-f]{6});$/im);
if (!bar) throw Error('Missing GPUI window color in ide/src/ui.rs');
const page=readFileSync('next/index.html','utf8').replaceAll('SHELL_COLOR','#'+bar[1]);
const version = createHash('sha256').update(page);
// Cache changes to shared workers, relay resources and the manual together.
for(const file of readdirSync('dist').sort()) {
  if (/\.(?:js|json|css)$/.test(file)) version.update(readFileSync('dist/'+file));
}
for (const file of readdirSync(out).sort()) version.update(readFileSync(out+file));
const key=version.digest('hex').slice(0,16);
const index=page.replaceAll('BUILD_ID',key);
writeFileSync(out+'index.html',index);
// Existing /next/ bookmarks use the same resources relative to their own URL.
writeFileSync(out+'alias.html',index.replace('<base href="./next/">','<base href="./">'));
const wasm=out+'ember_next_bg.wasm';
writeFileSync(wasm+'.br',brotliCompressSync(readFileSync(wasm),{params:{[constants.BROTLI_PARAM_QUALITY]:5}}));
JS
mkdir -p dist/next
cp -R "$out"/. dist/next/
