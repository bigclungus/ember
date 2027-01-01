# Ember IDE

[Open the IDE](https://apps.clung.us/ember/) · [Files](#workspaces-and-files) · [Live assembly](#live-assembly) · [Debugger](#debugger) · [Hardware](hardware.md) · [Sharing](#live-collaboration) · [Chat](#optional-relaypool-chat)

The web IDE uses the same GPUI editor, Explorer, chat, hardware panels and CPU inspector as the [desktop IDE](../ide/README.md). Right-click a file or folder in Explorer to create, rename or delete items or copy a path. You can also set the build entry from a file's menu. Imported folders are snapshots. Changes stay in this browser until you export a ZIP.

The first time you open a workspace, the editor copies any earlier browser files into a new storage slot. If you already used the GPUI editor, press F1 and choose **Recover earlier browser workspace** to import the old copy. Download your current workspace first if you want to keep both. Old fork links continue to open a separate workspace.

The Rust compiler, assembler and CPU run in your browser. Use Ctrl+P to switch files, Ctrl+Shift+F to search the workspace, F12 to jump to a declaration and F1 for commands. The editor suggests names and snippets. Compiler errors appear inline and in Problems. The entry selector above the editor chooses the root of the Ember build. A standalone assembly tab runs its own program.

## Editing code

Type an opening bracket, brace, parenthesis or quote with text selected to wrap it. Ctrl+/ or Command+/ toggles line comments. Ctrl+Space requests completions at the cursor. Choosing a name after `::` or `.` replaces only the identifier. The menu uses open buffers, declarations in the workspace and the most recent compiler information. Complex expressions can still require an explicit type.

Typing updates symbols locally. Diagnostics refresh after 1.5 seconds of idle time, or 800 milliseconds with Live ASM. During a session, Step and Continue use the program you started. To run changed code, stop the session and run again.

On the web, tap the expand icon beside the bottom panel’s close button to fill the screen with **Output**, **Problems**, **Memory** or **Stack**. You can switch tabs while expanded. Tap the same control again or press Escape to restore the previous height. Choosing a problem returns to its source line.

## Undo and local history

On a phone, tap the curved arrows beside **Run** to undo and redo. Keyboard users can use Ctrl+Z or Command+Z and add Shift to redo. The web editor also handles undo and redo gestures when the browser sends them.

Tap the clock at the right of the tabs, choose **Local history** from a file’s context menu, or press F1 and search for **Local history**. Choose a revision from the list or step through edits with the arrows. **Changes** shows what restoring would remove in red and add in green. **File** previews the entire earlier file. Use the filename at the top to switch files, including deleted ones.

**Restore** applies that version as a new edit and keeps later revisions. In a shared workspace the restored contents are shared like any other edit. In a desktop folder, save the restored buffer to write it to disk. If the live file changed during preview, reload history to review the new comparison first.

History starts when this version of the editor sees a file. It stays on this device, outside ZIP downloads, Git and shared workspace data. Guest and temporary desktop sessions keep their own history in memory. Opening a replacement browser workspace clears that slot’s history. Each workspace keeps up to 50,000 changes, pruning the oldest in batches when the count or the 24 MiB edit budget is reached.

## Workspaces and files

The IDE autosaves browser files. Clearing site storage removes them. Press F1 and choose **Download workspace ZIP** for a portable copy with hardware, peripherals and dependency files. Chat, editor state and downloaded library caches stay out of the ZIP.

Choose **Import folder snapshot** or **Open workspace ZIP** to replace the active workspace after confirmation. Edits stay in your browser. Download a ZIP to take the changes back to disk. Use the desktop IDE for live filesystem access.

A folder can contain several projects. The IDE looks for the shallowest main.mbr, main.ember, lib.mbr or lib.ember, in that order at the same depth. Click **Entry** to switch projects. Modules and local includes resolve from the directory containing the selected entry. For example, opening a parent folder and selecting std/lib.mbr lets mod mem load std/mem/mod.mbr. The sidebar lists directories containing supported source files. Opening a parent folder does not implicitly import sibling projects.

## Editing and building

Choose **Entry** to select the application or library to compile. Check **Problems** for diagnostics and select a message to jump to its source. See [projects](projects.md) for dependencies and tests.

## Documentation comments

Write `///` lines above a declaration. Plain `//` comments between them or before the declaration are ignored. A blank line or `////` divider ends the group. Use a bare `///` for a paragraph break. Hover a name or expand a completion to read docs from the current sources, including libraries. Use **Show documentation** in the command palette to read docs at the cursor.

```ember
/// Returns twice [n].
///
/// See [triple] for the `n * 3` version.
fn twice(n: Uint) = n + n
fn triple(n: Uint) = n * 3
```

The IDE also indexes [ember-std](https://github.com/Centronias/ember-std) at build time. Type `std::mem::` for suggestions, hover a name for its declaration and doc comments, or use F12 to open the read-only source. Declare your dependency and imports as usual. The reference snapshot may differ from a project pin. Unqualified names use a name-based lookup, so prefer qualified paths for ambiguous names.

## Live assembly

Select **Live ASM** on an Ember file to compile after a short pause while editing. The second editor shows the generated assembly beside your code. Use **Copy assembly into a new file** for an editable copy.

## Debugger

Click the gutter or press F9 to toggle a breakpoint. F5 starts or resumes debugging. Step over with F10, into a call with F11 and out with Shift+F11. Memory accepts addresses and labels.

In the debugger, **Call stack** lists the current function first. Select a function to inspect its parameters and locals, or select its file and line to visit the call site. The arrow stays on the executing frame. Expand a variable to see its fields, elements, or pointer target. Select an address to highlight that storage in **Memory**. **Statics** shows program-wide values separately. The **Memory** and **Stack** buttons below the registers open the live CPU views, including on phones.

Use **Step instruction** for a single CPU instruction. Restart after editing to load a new build. Breakpoints and source mappings apply to the program being debugged.

### Memory and stack

Use **Go to memory address** to inspect a word or byte. Follow the program counter or stack pointer during execution. The running program keeps the original source mappings until restarted.

## Hardware

The circuit board icon or **Configure hardware** opens the [hardware editor](hardware.md) in **Setup**. On small screens it opens full screen. **Add device** creates an editable TypeScript file for a peripheral. The visual editor updates `board.toml` as you make changes. Edit the file in the source editor to preserve comments. Run or debug an entry to use the board. Only approve TypeScript you trust. The web IDE opens the **Board** tab beside Output when a board starts. Switch tabs or hide the panel without stopping the simulation. The expand button gives the devices the full screen. Use **Show running board** to return to the tab.

## Live collaboration

Choose **Share → Start sharing → Copy link**. Anyone with the link can edit all IDE workspace files, including unsaved buffers. Share it only with trusted people. Guests open a separate in-memory workspace. Their browser files stay private. The host's browser workspace autosaves as usual.

On desktop, open **Share** from the left bar in either Software or RTL. One session covers the workspace. Select a collaborator to jump to their file and cursor. Verilog, SystemVerilog, headers and text memory images travel with your software files, even when no software entry point exists. Guests can edit these files in the browser or desktop IDE. Desktop hosts use **Save All** to write shared drafts to disk. A peer removing a source from the session never deletes the host’s disk copy.

Up to eight people can join. Change your display name in Share. Colored carets and highlights show where other people are editing. Undo and redo target your own typing. Board configuration and new peripheral files are shared like other workspace files. Draft board forms, debugger state, breakpoints and AI chat stay local. Review shared TypeScript before running it.

**Stop sharing** revokes the link. Guests can choose **Share → Fork locally** to save the current files in a separate browser workspace and leave the session. The fork action remains available after sharing ends until the guest closes the tab. Press F1 and type **Switch to** to open another saved workspace. Download a ZIP for a portable copy.

The server holds temporary signaling messages and encrypted relay packets in memory. It does not store workspace history. The invitation key stays in the URL fragment and client tabs. Direct WebRTC connections use Cloudflare STUN and may reveal network addresses to peers. If a direct connection fails, encrypted updates travel through the same app's HTTP relay.

## Optional RelayPool chat

Select Ember or assembly in either editor and press Ctrl+I or tap the sparkle icon. In the desktop IDE, sign in from Chat or Lab for a shared 24-hour session. The desktop app uses your operating system’s credential store to resume that session after a restart. In the web IDE, choose **Sign in with Pocket ID** and confirm the connection in the dashboard tab. Users with dashboard access receive a separate chat session for up to one hour. The RelayPool key stays on the server. Connection settings and conversation stay in memory until reload. Disconnect clears them and revokes the hosted session.

The chat settings gear also lets you connect your own trusted RelayPool API base (including `/v1`) and token. For a custom relay, enable the OpenAI-compatible `/models` and `/responses` endpoints. The endpoint must accept browser requests from the IDE origin, including authorization and JSON headers. Use HTTPS or a local loopback endpoint.

On phones, chat occupies the screen. The model and reasoning controls are below the message box. Chat selects Sol 6.2 with medium reasoning when the relay advertises it. Otherwise both choices default to auto.

Use **Preview** to check the context before sending. **Ask** is read-only. It sends the prompt, recent turns, reference excerpts and the indicated code context. Start a new chat to clear earlier turns.

**Agent** starts with open tab names and a limited file listing. It reads and searches files on demand and can build and run the project on a separate CPU without peripheral scripts. Expand **Activity** to see interim replies, public reasoning summaries when available, and tool results. Edits take effect immediately, including in shared workspaces. Use **Stop** to interrupt a request. Use Undo or History in the affected editor to roll back a change.

For RTL, open a local folder in the desktop IDE and install Verilator, GNU Make and a C++ compiler. Ask Agent to lint a module, simulate it, or run a testbench such as `test/tb_uart.sv`. The check uses the current editor contents, including unsaved and shared edits. Choose **Allow once** only for code you trust. The tools and generated program run with your account’s permissions, and the model receives the output. Browser sessions, guests and Ask mode cannot launch native checks.

Each build indexes the user guides, language and assembly references, and examples. The IDE pairs them with live Rust toolchain metadata, symbols and diagnostics. Reload after a release to pick up the new editor and compiler together.
