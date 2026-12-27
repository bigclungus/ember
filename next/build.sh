#!/usr/bin/env bash
# Run after staging the shared compiler and Classic assets in deploy/build.sh.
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
esbuild next/worker.ts next/app.ts next/chat.ts --bundle --minify --target=es2022 --format=esm --external:node:* --outdir="$out"
cp dist/ember_cpu_web.wasm ide/assets/ember.png "$out"
cp next/fonts/LICENSE "$out/font-license.txt"
node --input-type=module - "$out" <<'JS'
import {brotliCompressSync,constants} from 'node:zlib';
import {readFileSync,writeFileSync,readdirSync} from 'node:fs';
import {createHash} from 'node:crypto';
const out = process.argv[2]+'/';
// Reuse the scoped browser chat and login UI without loading Monaco.
const source = readFileSync('web/index.html','utf8');
const panel = source.match(/<aside id="chat"[\s\S]*?<\/aside>/)?.[0];
const preview = source.match(/<dialog id="preview"[\s\S]*?<\/dialog>/)?.[0];
if(!panel || !preview) throw Error('Missing browser chat template');
const chat = '<!doctype html><html lang="en"><head><base href="../"><meta charset="utf-8"><title>Ember assistant</title>'+
  '<link rel="stylesheet" href="codicon.css"><link rel="stylesheet" href="ide.css">'+
  '<style>body{display:block;background:#171b24}#chat{width:100%;height:100%;border-left:1px solid #2b303c}#chat>.bar{height:38px}#chat button{min-width:28px;min-height:28px}#chat .bar .codicon{font-size:15px}</style>'+
  '</head><body><button id="ask" hidden></button>'+panel+preview+
  '<script type="module" src="next/chat.js?v=BUILD_ID"></script></body></html>';
// The Classic entry includes the stamp for shared chat modules, CSS, the
// standard library and the manual. Invalidate both clients together.
const page=readFileSync('next/index.html','utf8');
const version = createHash('sha256').update(chat).update(page).update(readFileSync('dist/index.html'));
for (const file of readdirSync(out).sort()) version.update(readFileSync(out+file));
const key=version.digest('hex').slice(0,16);
writeFileSync(out+'chat.html',chat.replace('BUILD_ID',key));
const index=page.replace('BUILD_ID',key);
writeFileSync(out+'index.html',index);
// Existing /next/ bookmarks use the same resources relative to their own URL.
writeFileSync(out+'alias.html',index.replace('<base href="./next/">','<base href="./">'));
const wasm=out+'ember_next_bg.wasm';
writeFileSync(wasm+'.br',brotliCompressSync(readFileSync(wasm),{params:{[constants.BROTLI_PARAM_QUALITY]:5}}));
JS
mkdir -p dist/next
cp -R "$out"/. dist/next/
