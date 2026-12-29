#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/node_modules/.bin:$PATH"
tsc -p next/tsconfig.json
mkdir -p build
esbuild next/storage.test.ts --bundle --format=esm --platform=node --external:fflate --outfile=build/storage.test.mjs
esbuild next/history-db.test.ts --bundle --format=esm --platform=node --outfile=build/history-db.test.mjs
esbuild next/share.test.ts --bundle --format=esm --platform=node --outfile=build/share.test.mjs
esbuild next/chat.test.ts --bundle --format=esm --platform=node --outfile=build/chat.test.mjs
esbuild next/board.test.ts --bundle --format=esm --platform=node --outfile=build/board.test.mjs
node --test build/board.test.mjs build/chat.test.mjs build/history-db.test.mjs build/share.test.mjs build/storage.test.mjs next/engine.test.ts next/preview.test.ts
