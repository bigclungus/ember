# Ember IDE

[Open the IDE](https://apps.clung.us/ember/) · [Files](#workspaces-and-files) · [Live assembly](#live-assembly) · [Debugger](#debugger) · [Hardware](hardware.md) · [Sharing](#live-collaboration) · [Chat](#optional-relaypool-chat)

The web IDE uses the same GPUI editor, Explorer and CPU inspector as the [desktop IDE](../ide/README.md). Right-click a file or folder in Explorer to create, rename or delete items or copy a path. You can also set the build entry from a file's menu. Imported folders are snapshots. Changes stay in this browser until you export a ZIP.

[Ember Classic](https://apps.clung.us/ember/classic/) keeps earlier browser workspaces and shared sessions, board simulation and mobile controls. Use Classic to export an older workspace as a ZIP, then choose **Open workspace ZIP** in the editor. The sections on phone controls, disk access, hardware and collaboration below describe Classic.

Both versions run the Rust compiler, assembler and CPU in your browser. Use Ctrl+P to switch files, Ctrl+Shift+F to search the workspace, F12 to jump to a declaration and F1 for commands. The editor suggests names and snippets. Compiler errors appear inline and in Problems. The entry selector above the editor chooses the root of the Ember build. A standalone assembly tab runs its own program.

On phones the filename opens file tabs and assembly tools. Tap the code to edit with a single toolbar. Tap **Done** to restore the other controls.

## Editing code

Type an opening bracket, brace, parenthesis or quote with text selected to wrap it. Ctrl+/ or Command+/ toggles line comments. Ctrl+Space requests completions at the cursor. Choosing a name after `::` or `.` replaces only the identifier. The menu uses open buffers, declarations in the workspace and the most recent compiler information. Complex expressions can still require an explicit type.

Typing updates symbols locally. Diagnostics refresh after 1.5 seconds of idle time, or 800 milliseconds with Live ASM. During a session, Step and Continue use the program you started. To run changed code, stop the session and run again.

## Workspaces and files

The IDE autosaves browser files. New browser workspaces start with your old playground drafts and ASM slots. If you already used both editors, press F1 and choose **Recover playground files** to copy a saved file without overwriting your work. Clearing site storage removes browser files. Use **ZIP** next to the workspace name in Explorer to download all workspace files with their folder structure, including current editor changes, hardware, and dependency manifests and locks. The archive excludes the chat, generated assembly views, downloaded library caches and files outside the IDE project. Extract the ZIP and choose **Open local folder** to reopen it.

In browsers with a directory picker, Open local folder switches to a separate project. It reads UTF-8 Ember and assembly files up to 1 MB each, skipping hidden and build directories. Save (Ctrl+S) writes the active file explicitly and checks for external edits. Reopen the folder after reloading. Local file names and contents stay out of browser storage. Import and Download are also available without folder access.

A folder can contain several projects. The IDE looks for the shallowest main.mbr, main.ember, lib.mbr or lib.ember, in that order at the same depth. Click **Entry** to switch projects. Modules and local includes resolve from the directory containing the selected entry. For example, opening a parent folder and selecting std/lib.mbr lets mod mem load std/mem/mod.mbr. The sidebar lists directories containing supported source files. Opening a parent folder does not implicitly import sibling projects.

## Editing and building

Choose **Entry** to select the application or library to compile. Check **Problems** for diagnostics and select a message to jump to its source. Open **Tokens**, **AST** or **Machine** in the bottom panel to inspect compilation. See [projects](projects.md) for dependencies and tests.

## Documentation comments

Write `///` lines above a declaration. Plain `//` comments between them or before the declaration are ignored. A blank line or `////` divider ends the group. Use a bare `///` for a paragraph break. Hover a name or expand a completion to read docs from the current sources, including libraries. On touchscreens, put the cursor on the name and tap the book in the editing strip. The command palette also has **Show documentation at cursor**.

```ember
/// Returns twice [n].
///
/// See [triple] for the `n * 3` version.
fn twice(n: Uint) = n + n
fn triple(n: Uint) = n * 3
```

Brackets link to a declaration when the IDE can resolve it. Backticks only format code. Library authors only need to distribute their source.

The IDE also indexes [ember-std](https://github.com/Centronias/ember-std) at build time. Type `std::mem::` for suggestions, hover a name for its declaration and doc comments, or use F12 or Ctrl/Cmd-click to open the read-only source. On phones, put the cursor on a name and tap **Go to definition** on the editing toolbar. The standard library snapshot is for reference only. Declare your repository and imports as usual. The snapshot revision appears in the file tree and may differ from a project pin. Unqualified names use a name-based lookup, so prefer qualified paths for ambiguous names.

## Live assembly

Select **Live ASM** on an Ember file to compile after a short pause while editing. The second editor shows the generated assembly beside your code or below it on a phone. Select a source line to find the corresponding instructions. Select instructions to highlight mapped lines in the first corresponding source file. Startup code and some labels have no mapping.

## Debugger

Click the gutter or press F9 to toggle a breakpoint. F5 starts or resumes debugging. Step over with F10, into a call with F11 and out with Shift+F11. Use EmberASM above the editor to view generated instructions or save an editable copy. Value evaluates an expression on an isolated CPU. Memory accepts addresses and labels.

In the debugger, **Call stack** lists the current function first. Select a function to inspect its parameters and locals, or select its file and line to visit the call site. The arrow stays on the executing frame. Expand a variable to see its fields, elements, or pointer target. Select an address to highlight that storage in **Memory**. **Statics** shows program-wide values separately. The **Memory** and **Stack** buttons below the registers open the live CPU views, including on phones.

Use **Step instruction** for a single CPU instruction. Restart after editing to load a new build. Breakpoints and source mappings apply to the program being debugged.

### Memory and stack

- **Memory** shows decimal row addresses. Add the column offset to get the byte address. Select **Word** for four-byte steps or **Byte** for single-byte steps. Jumping to an unaligned address switches to bytes. Enter a decimal address or label to jump there. **Follow PC** tracks the next instruction.
- **Stack** shows the reserved words (983040 to 1048575 by default) unless `@conf:noStack` is present. The stack grows downward. **Follow SP** tracks the top occupied word. An empty stack has SP equal to the memory size.
- Choose **DEC**, **HEX**, **ASCII** or **ASM** for the grid. Select a word to inspect all four formats together. Arrow keys move the selection within the grid. Selecting a word or jumping to an address turns off following.
- Writes flash even when the value stays the same. Inspecting a keyboard register leaves queued events available to the program.
- Each view remembers its own **Rows** setting in this browser. **Auto** fits the available height.

## Value inspector

In the **Value** panel, enter an expression such as `String::new("abcd")` if the project defines that constructor. Press **Inspect** or Enter. The inspector uses project declarations and initialized statics on a fresh CPU. It skips `main`, so local variables in that function and live debugger state are unavailable. The expression must produce a value within 100,000 instructions.

Expand fields to follow pointers or view array and slice elements. Addresses are decimal byte addresses in the isolated CPU. Offsets are relative to the containing object or the start of the element data. Bytes are shown in memory order, up to 16 per row. The inspector flags cycles, invalid tags and out-of-range addresses. A valid address does not establish ownership or pointer lifetime.

## Live collaboration

Choose **Share → Start sharing → Copy link**. Anyone with the link can edit all IDE workspace files, including unsaved buffers. Share it only with trusted people. Guests open a separate in-memory workspace. Their browser files stay private. The host's browser workspace autosaves as usual. In a local folder, edits stay in the IDE until the host saves them. A remote rename or delete changes the shared file tree and leaves existing files on disk alone.

Up to eight people can join. Change your display name in Share. Select a person to jump to their file and cursor. Colored carets and highlights show other people's positions and selections. Undo and redo target your own typing. Apply or save Hardware to publish the board and any new peripherals together. Draft board forms, debugger state, breakpoints and AI chat are local. Review shared TypeScript before running it.

Keep at least one participant connected. **Stop sharing** revokes the link. Closing the host tab leaves the session available to remaining participants. Guests can choose **Share → Fork to my workspace** and name their copy. This saves the current files and hardware draft in this browser and leaves the session. Later edits are independent. The fork action remains available after sharing ends until the guest closes the tab. Click the workspace name in Explorer to switch between the original browser workspace and saved forks. Download a ZIP for a portable copy.

The server holds temporary signaling messages and encrypted relay packets in memory. It does not store workspace history. The invitation key stays in the URL fragment and client tabs. Direct WebRTC connections use Cloudflare STUN and may reveal network addresses to peers. If a direct connection fails, encrypted updates travel through the same app's HTTP relay.

## Optional RelayPool chat

Select Ember or assembly in either editor and press Ctrl+I or tap the sparkle icon. Choose **Sign in with Pocket ID** and confirm the connection in the dashboard tab. Users with dashboard access receive a separate chat session for up to one hour. The RelayPool key stays on the server. Connection settings and conversation stay in memory until reload. Disconnect clears them and revokes the hosted session.

You can also connect your own trusted RelayPool API base (including `/v1`) and token. The endpoint must accept browser requests from the IDE origin, including authorization and JSON headers. Use HTTPS or a local loopback endpoint.

On phones, chat occupies the screen and the gear opens model settings.

`Load models` queries `/models`. Chat selects Sol 6.2 with medium reasoning when the relay advertises it. Otherwise both choices default to auto. You can select another model or a custom pool ID and choose a reasoning effort supported by that route. Ask sends the prompt, recent turns, reference excerpts and the indicated code context to `/chat/completions`. Review the scope before sending. Docs only shares no new code. New chat clears earlier turns. Agent uses tools until it finishes or you press Stop. With Workspace selected it starts with open tab names and a short file list, then reads or searches files on demand. The activity feed shows interim replies, public reasoning summaries when available, and tool results. It can build and run the shared project on a separate CPU without peripheral scripts. Edits take effect immediately in the shared scope. Undo in the affected editor to roll back an edit. For disk-backed files in Classic, use Save to write to disk.

Each build indexes the user guides, language and assembly references, and examples. The IDE pairs them with live Rust toolchain metadata, symbols and diagnostics. Reload after a release to pick up the new editor and compiler together.
