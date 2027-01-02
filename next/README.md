# Ember IDE for the web

[Open Ember](https://apps.clung.us/ember/) in a desktop browser with WebGPU or WebGL2. Earlier browser workspaces migrate on first use. Press F1 for **Recover earlier browser workspace** if you already used both editors. Old bookmarks, invitations and local fork links open the same editor.

The browser runs the GPUI editor, Explorer, chat, hardware setup, live device panels, symbol index, language services, diagnostics, themes and workspace model from `ide/src`. Chat runs the same pi-rs agent loop, Responses parser, workspace tools and edit acknowledgements as desktop. The browser supplies fetch, sign-in and the isolated compiler worker. The browser window and commands are in `next/src`. A dedicated worker runs the existing web compiler, assembler and CPU. An independent worker handles checks and tests while debugging.

- Press F1 for commands, Ctrl or Command + P to open a file, F5 to run, F9 to toggle a breakpoint, F10 to step over, F11 to step into and Shift + F11 to step out. Use the toolbar when a browser reserves a key.
- Use the top-left activity bar button to hide or restore the column of icons. On phones it stays in place while you swipe through the other toolbar buttons. The browser remembers this choice. Ctrl+B or Cmd+B toggles Explorer separately.
- Tap **Software** or **RTL** under the file tabs to return to the last source on that side without changing the CPU entry. **RTL files** lists sources, headers and memory images. Choose **New RTL file** to start with `top.sv` or enter your own path. With no open tabs, choose **Open RTL files** on the welcome screen.
- On a narrow screen, tap the Files icon to open Explorer at full width. Choose a file to return to the editor, or close Explorer with the × button.
- Tap the history icon at the right end of the row below the file tabs to browse or restore earlier edits.
- On phones, tap the top-right sidebar icon to open the CPU inspector below the toolbar. Step through code with the registers, call stack and variables visible. Tap the same icon to return to the editor, or tap a stack frame’s source location to jump there.
- Right-click files and folders to manage them in Explorer. Ember has its own browser storage. A folder or ZIP import replaces only the current workspace after confirmation. Folder imports are snapshots. Download a ZIP to keep changes outside this browser. Avoid opening the same workspace in several tabs.
- Use Ctrl or Command + I for chat. Ask and Agent start with open tabs and a compact file listing. Both can read and search workspace files and look up references. Only Agent can edit, build and run programs on a separate CPU. Use Stop to interrupt a turn or Undo in each affected editor to revert edits.
- **Configure hardware** opens the Setup tab. Adding a peripheral writes its editable source and updates `board.toml`. Run or debug the project to see its simulated devices in the Board tab. Approve only trusted TypeScript.
- Choose **Share** to create a private edit link. Guests can use **Fork locally** to save an independent workspace. If the host or relay drops out, leave the editor open. It retries automatically and merges edits when the host returns. Unsynced guest edits live in memory. Fork before leaving or reloading to keep a copy. Press F1 and type **Switch to** to return to another workspace.
- Desktop and browser peers can edit Verilog and SystemVerilog sources, headers and text memory images together, including projects with no software entry. Folder imports, ZIP downloads and forks include `.v`, `.sv`, `.vh`, `.svh`, `.mem`, `.hex` and `.binmem`. Build and Run in the browser use the software entry. Use the desktop IDE for RTL simulation and synthesis.

## Editing code

Type an opening bracket, brace, parenthesis or quote with text selected to wrap it. Ctrl+/ or Command+/ toggles line comments. Ctrl+Space requests completions at the cursor. Choosing a name after `::` or `.` replaces only the identifier. The menu uses open buffers, declarations in the workspace and the most recent compiler information. Complex expressions can still require an explicit type.

Typing updates symbols locally. Diagnostics refresh after 1.5 seconds of idle time, or 800 milliseconds with Live ASM. During a session, Step and Continue use the program you started. To run changed code, stop the session and run again.

## Build and test

Use Node 24, the repository's pnpm version and stable Rust. Install the WebAssembly target and the bindings generator matching the lockfile.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
pnpm install --frozen-lockfile
pnpm build
pnpm test:next
```

The build stages the browser editor, workers and server in `dist/`. For GPUI-only iterations after a normal web build, run `bash next/build.sh`. Serve the whole directory using `dist/server.mjs` with a Unix socket in `SOCKET_PATH`. Route HTTP from a loopback proxy to that socket, preserving the URL path.

The outer window color comes from `BAR` in `ide/src/ui.rs`. The build uses it for the page, loading screen and Safari tint. Leave the outer bars of fullscreen views transparent so the GPUI window background shows through. Add new fullscreen views to the mobile edge checks in `next/smoke.mjs`.

For the optional interactive browser test, expose the staged server at `http://127.0.0.1:29420/` and start Chromium with a fresh profile and loopback debugging port 29421. Run `node next/smoke.mjs`. It creates an isolated browser context, runs and tests the example, steps the debugger, edits source and checks that the edit survives reload. It compares the rendered top and bottom edges to the declared page tint. A simulated model exercises direct edits, isolated execution and undo in Agent, then read-only tools in Ask.
