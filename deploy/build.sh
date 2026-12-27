#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

rm -rf build/web build/deploy
tsc
node build/deploy/templates.mjs
cargo build --locked --manifest-path web/Cargo.toml --target wasm32-unknown-unknown --release
cp "${CARGO_TARGET_DIR:-target}"/wasm32-unknown-unknown/release/ember_cpu_web.wasm build/web/

cp node_modules/fflate/esm/browser.js build/web/fflate.js
sed -i "s|from 'fflate'|from './fflate.js'|" build/web/ide-zip.js
cp node_modules/marked/lib/marked.esm.js build/web/marked.js
sed -i "s|from 'marked'|from './marked.js'|" build/web/chat-markdown.js
# Stage only runtime files. Tests import these same compiled modules.
mkdir -p dist
rm -f dist/{peripherals.js,ide.html,app.js,studio.js,syntax.js,style.css}
esbuild web/ide-toml.ts --bundle --target=es2022 --format=esm --outfile=build/web/ide-toml.js
esbuild web/collab.ts --bundle --target=es2022 --format=esm --minify --outfile=build/web/collab.js
cat node_modules/yjs/LICENSE node_modules/.pnpm/lib0@*/node_modules/lib0/LICENSE >dist/collab-license.txt
cp node_modules/fflate/LICENSE dist/fflate-license.txt
cp node_modules/marked/LICENSE dist/marked-license.txt
cp web/sdk.ts dist/sdk.txt
cp node_modules/typescript/LICENSE.txt dist/typescript-license.txt
cp node_modules/typescript/lib/typescript.js build/web/sdk-typescript.js
printf '\nexport default ts;\n' >>build/web/sdk-typescript.js
cp build/web/sdk-typescript.js dist/
modules=(collab.js template-sources.js device-files.js register-reference.js sdk.js sdk-loader.js bus.js machine.js text720.js board-render.js board-session.js board-worker.js board.js hardware.js keyboard.js chat-markdown.js marked.js ide-chat.js ide-relay.js ide-check.js runtime.js ide.js ide-frames.js test-worker.js ide-text.js ide-files.js ide-zip.js fflate.js ide-language.js ide-toml.js github.js value.js types.js toolchain.js analysis.js language.js compiler.js debugger.js assembler.js program-storage.js cpu.js ember_cpu_web.wasm)
cp deploy/start deploy/app-index.json build/deploy/{server,rooms}.mjs web/{index.html,ide.css,hardware.css} "${modules[@]/#/build/web/}" dist/
# Local Monaco AMD distribution. Only the editor, worker and font are used.
mkdir -p dist/vs
cp -R node_modules/monaco-editor/min/vs/{loader.js,base,editor} dist/vs/
cp node_modules/monaco-editor/{LICENSE,ThirdPartyNotices.txt} dist/vs/
cp node_modules/@fontsource/jetbrains-mono/files/jetbrains-mono-latin-400-normal.woff2 dist/mono.woff2
cp node_modules/@fontsource/jetbrains-mono/LICENSE dist/mono-license.txt
cp node_modules/@vscode/codicons/dist/{codicon.css,codicon.ttf} dist/
cp node_modules/@vscode/codicons/LICENSE dist/codicon-license.txt
cp node_modules/@vscode/codicons/LICENSE-CODE dist/codicon-code-license.txt
node build/deploy/reference.mjs
node build/deploy/stamp.mjs dist/ide-stdlib.json dist/ide-reference.json dist/{index.html,ide.css,hardware.css} "${modules[@]/#/dist/}"

# The web unit tests only need the shared compiler and Classic assets.
# Always stage the GPUI entry point for a deployable build.
if [[ ${1:-} != --web-only ]]; then
  bash next/build.sh
fi
