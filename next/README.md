# Ember IDE browser preview

[Try the preview](https://apps.clung.us/ember/next/) in a desktop browser with WebGPU or WebGL2. The [original IDE](https://apps.clung.us/ember/) stays at the existing address during evaluation.

The browser runs the GPUI editor, Explorer, symbol index, language services, diagnostics, themes and workspace model from `ide/src`. The browser window and commands are in `next/src`. A dedicated worker runs the existing web compiler, assembler and CPU. An independent worker handles checks and tests while debugging.

- Press F1 for commands, Ctrl or Command + P to open a file, F5 to run, F9 to toggle a breakpoint, F10 to step over, F11 to step into and Shift + F11 to step out. Use the toolbar when a browser reserves a key.
- The preview has its own browser storage. A folder or ZIP import replaces only the preview workspace after confirmation. Folder imports are snapshots. Download a ZIP to keep changes outside this browser. Avoid opening the same workspace in several tabs.
- Use Ctrl or Command + I for chat. Select Agent and the workspace scope to share open tab names and a limited file listing. The agent can read files, search, build and run in a separate CPU, and edit directly. Use Stop to interrupt it, or undo in each affected editor. Ask is read-only.
- The preview runs CPU programs. Use the original IDE for simulated board peripherals, collaboration and mobile workflows.

## Build and test

Use Node 24, the repository's pnpm version and stable Rust. Install the WebAssembly target and the bindings generator matching the lockfile.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
pnpm install --frozen-lockfile
pnpm build:next
pnpm test:next
```

The combined build stages both clients and the server in `dist/`. For preview-only iterations after a normal web build, run `bash next/build.sh`. Serve the whole directory using `dist/server.mjs` with a Unix socket in `SOCKET_PATH`. Route HTTP from a loopback proxy to that socket, preserving the URL path. Keep both clients in the published build until the preview is approved for migration.

For the optional interactive browser test, expose the staged server at `http://127.0.0.1:29420/` and start Chromium with a fresh profile and loopback debugging port 29421. Run `node next/smoke.mjs`. It creates an isolated browser context, runs and tests the example, steps the debugger, edits source and checks that the edit survives reload.
