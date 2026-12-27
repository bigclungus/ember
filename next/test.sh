#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/node_modules/.bin:$PATH"
tsc -p next/tsconfig.json
mkdir -p build
esbuild next/storage.test.ts --bundle --format=esm --platform=node --external:fflate --outfile=build/storage.test.mjs
node --test build/storage.test.mjs next/engine.test.ts next/preview.test.ts
