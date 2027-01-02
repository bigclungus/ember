# Ember desktop

Ember desktop is a Rust and GPUI application for Apple silicon Macs, x86-64 Windows and x86-64 Linux. The compiler, assembler and CPU run in the application. The editor uses GPUI Kit. A project with TypeScript peripherals runs them in a private QuickJS runtime on the simulation thread. A bare CPU program needs no JavaScript runtime. The application needs no webview or Node installation on the user's machine.

[Download the latest release](https://github.com/bigclungus/ember/releases/latest). For the portable tarball, Arch, Debian and Fedora packages, system dependencies and Linux updates, see [Linux installation](LINUX.md). See [builds, updates and signing](RELEASE.md) for the distribution process. Test these early builds on a copy of your project.

## Verilog and FPGA development

Open a trusted local folder containing your software and HDL. Explorer groups mixed projects into **Software**, **RTL** and **Project**. Expand **RTL Design** below the files in RTL mode for hierarchy, modules and breakpoints. Select a file in Explorer or the shared tab strip to switch tools in the same window. **Software** and **RTL** in the title bar switch back to the last editor in each mode. **Ctrl+Tab** does the same on all desktop platforms.

| Active file | Run and step | Tools |
| --- | --- | --- |
| Ember or ASM | Run the software CPU and step through code | CPU inspector, memory, stack and simulated devices |
| Verilog or SystemVerilog | Play a Verilator trace and step between clock edges | Design hierarchy, signal inspector, Waveforms, Tests, Hardware and Lab |

Select the beaker on the left rail or **Tests** in the bottom panel. Choose **Run all** for the current Ember entry or detected RTL testbenches. Select a result for details and use its source link to jump to the code. Each mode retains its own results.

Switching preserves the debugger and waveform state. The simulators have independent clocks and memory. In **RTL**, press **F1** and try **Open Tang Nano 20K UART probe example** to [test a design](latch/README.md#try-the-tang-nano-20k) without writing firmware.

For a CPU design, choose **FPGA → Configure Firmware…** to [pin an Ember or ASM entry and ROM width in `fpga.toml`](../docs/firmware.md#pin-the-firmware-to-a-project). Load the image in RTL with `initial $readmemh("firmware.hex", store);`. Without a pin, the selected Ember entry or active ASM tab supplies the image.

Configure **RTL → Hardware**. In **Lab**, select **Sign in**, complete browser sign-in and **Take control**. **Build & Flash** compiles the firmware separately from the debugger. After confirmation, Ember synthesizes, routes, checks timing, packs and loads the design into the Tang Nano 20K's volatile SRAM. Follow the current step in the bottom status bar, even while editing software. Watch the [Lab UART console](../lab/README.md) for boot output, then **Release** the board.

## Install or update on Linux

Run this as your desktop user on x86-64 Linux. Arch uses [Option 2](LINUX.md#option-2-system-wide-arch-package) and asks for confirmation through `sudo pacman -U`. New installations on Debian, Ubuntu and Fedora use apt or dnf. Other distributions get the per-user install.

```sh
curl -fsSL https://github.com/bigclungus/ember/releases/latest/download/install-linux.sh | bash
```

[Review the installer](packaging/linux/install-linux.sh). Each release pins its own package URLs and SHA-256 digests. If you installed the portable version on Arch, update it in Ember to keep using that copy.

![Ember running the Starter project with the board memory map and CPU registers open](assets/workbench.png)

## Build from source

Use stable Rust 1.98 or newer, Node.js 24 and the version of pnpm in the repository's package.json. On Windows use the MSVC Rust toolchain, Visual Studio's C++ workload and the Windows SDK. On a Mac install Xcode with the Metal tools. Run these commands from the repository root.

```sh
pnpm install --frozen-lockfile
git clone --depth 1 https://github.com/Centronias/ember-std.git build/ember-std
cargo run --release --locked --manifest-path ide/Cargo.toml
```

The second command is optional. The build reads committed source from that checkout for standard library completions, documentation and read-only source tabs. It never reads uncommitted library edits. A project's own dependencies still follow its manifest and lock. The shared CLI resolver uses the system `curl` executable for GitHub dependencies. Node runs esbuild during compilation to embed the simulator and SDK. The desktop crate has a separate lockfile so installing the CLI and building the browser app stay lightweight.

```sh
cargo test --locked --manifest-path ide/Cargo.toml
cargo test --locked --manifest-path ide/Cargo.toml --features ui-tests
cargo test --locked --workspace
pnpm test
```

To test sharing against the public relay, run `cargo test --locked --manifest-path ide/Cargo.toml web_peer_round_trip -- --ignored`. It starts a temporary session with a synthetic file and checks two-way edits and presence against the web collaboration client under Node.

## Try it

The first launch and each new workspace start empty. Create a file with **Ctrl+N** or **Command+N**. The default workspace automatically saves your edits. Existing projects, including an edited Starter workspace, are available under **Open workspace**.

To try the example, press **F1**, select **Open Starter workspace**, choose **Devices**, and press **F5**. Expect the display to say “Hello, Ember!” and GPIO pin 0 to light. Open **Live ASM**, select a line in the factorial function and press F9. **Debug** loads the first instruction. F5 continues to the breakpoint. Inspect a call frame, expand locals, and click an address to follow it in Memory.

Use the left rail for files, search, tests, expression evaluation, sharing and chat. The controls next to the Ember logo toggle the left activity bar, bottom panel and CPU inspector. **View → Toggle Left Activity Bar** also works. Ember remembers this choice separately from Explorer (Ctrl+1 or Cmd+1 in both modes). On narrow windows, hover over a panel icon to see its name. Drag the dividers to resize. The header uses the web theme as a draggable title bar. Linux falls back to the window manager’s own decorations when required.

At the bottom of Explorer, expand **Outline** to jump to declarations in the active Ember file or labels in assembly. Expand **Dependencies** to browse library sources or open or create the project manifest. Both sections start collapsed.

Click the gear at the bottom left or open **Preferences → Color Scheme** with **Command+Comma** on macOS or **Ctrl+Comma** elsewhere. Ember Coal matches the web editor. Dusk, Glacier and High Contrast change the editor and Live ASM palette. Preview with the arrow keys, save with Enter or cancel with Escape. Your choice stays on this device across workspaces and shared sessions.

A red dot beside a line number marks a breakpoint. Click the dot or press F9 on that line to clear it. A red underline marks a diagnostic listed in **Problems**.

The GPUI tests exercise tab navigation, edits, breakpoints, board configuration, starting and continuing the Starter program, populated device, memory and stack views, and stopping.

Use Ctrl on Windows and Linux or Command on macOS.

| Shortcut | Command |
| --- | --- |
| F1 | Search commands |
| Ctrl+Comma | Preferences → Color Scheme |
| Ctrl+B, Ctrl+J | Toggle Explorer, toggle last panel |
| Ctrl+P, Ctrl+Shift+F | Quick open, workspace search |
| Ctrl+F, Ctrl+G | Find in file, go to line |
| Ctrl+N, Ctrl+Shift+N, Ctrl+O | New file, new folder, open folder |
| Ctrl+S, Ctrl+Shift+S | Save file, save all |
| F12, Ctrl+click | Go to definition |
| Ctrl+Shift+B, Ctrl+I | Build, toggle Chat |
| F5, Shift+F5 | Run, pause or resume, stop |
| F9, F10, F11, Shift+F11 | Breakpoint, step over, step into, step out |

**Open local folder** reads UTF-8 project files. Pick an entry to switch between nested projects. An active assembly file builds independently. Changed local files have a dot and require an explicit save. Ember checks for external edits before writing. In a local folder, **New File** creates the file on disk immediately. **Rename file** and **Delete file** in the File actions menu operate on saved, unchanged files. Stop sharing first. Deletion requires confirmation and permanently removes the file. Named workspaces autosave in the per-user app data folder. Click the arrow at the right of the workspace name to switch. The **…** menu in Explorer contains file and workspace actions.

**New Folder** accepts relative paths such as `drivers/uart`. In a local project it creates the directories on disk immediately. Empty directories also survive named workspace saves and desktop ZIP export and import. Shared sessions transmit files, so peers see a folder once it contains a shared file.

Ember watches local folders for changes, including empty directories. External edits update clean tabs automatically. Hidden paths, generated directories (`build`, `dist`, `node_modules`, `target`), symlinks and unsupported files are skipped. Use **Refresh Folder** in Explorer or the **File** menu to rescan manually. Automatic refresh pauses while sharing. Hosts can explicitly refresh to share disk changes.

If a file with unsaved edits changes or disappears on disk, the editor keeps your edits and marks the conflict in the tab and Explorer. **Output** lists the affected paths. Save checks the original contents and refuses to overwrite external changes. To keep a copy, use **Export active file** with a different filename. Choose **Reload Active File from Disk** and confirm to discard that buffer and use the disk version. Other unsaved edits stay intact.

For a [multi-project workspace](../docs/projects.md#multi-project-workspaces), open the parent directory and expand **Dependencies**. Use **Create ember.workspace.toml** to list your projects and set local overrides. **Select project** picks the application or library to build and test. Go to definition opens editable workspace sources.

Use the browser IDE's **ZIP** button to move a project into desktop. Choose **Open workspace ZIP** in Explorer’s **…** menu and **Fork** to save a named workspace. You can also extract it and open the folder directly. The program accepts a folder or ZIP as its first command line argument. Legacy browser storage stays in the browser.

## Runtime and compatibility

* **Compiler and debugger** use the same instruction execution and fault mapping as WebAssembly. Build requests coalesce during slow dependency resolution. The simulator paces execution separately from editor redraws, shares copy-on-write RAM with debugger snapshots, and skips hidden screen rendering while running. **Stages** includes tokens, AST nodes, types, specializations, instructions and encoded words.
* **Hardware** edits board.toml and ordinary TypeScript files. Board form changes reserialize TOML, so use the text editor to retain comments. Configure settings and port maps with JSON objects. Oxc parses and transpiles TypeScript. It does not run a TypeScript type checker. Only imports from ./sdk or ./sdk.js resolve. QuickJS has a memory limit and interrupt deadline. Review untrusted code before running it. The VM runs inside Ember's process.
* **Screens** use GPUI quads, monospace text and full-frame image buffers. The unchanged Text720 template uses a Rust rasterizer. Edits restore the custom QuickJS rendering path. The canvas adapter supports fillRect, clearRect, fillText, createImageData and full-frame putImageData. Other browser and DOM APIs are unavailable. Audio starts muted.
* Right-click an Explorer row for file and folder actions. Local folder operations require saved files and a directory without hidden or unlisted items. The delete dialog shows the Ember Trash location for nonempty folders.
* **Share** is available in Software and RTL. One session includes unsaved buffers, HDL headers and memory images. Click a peer to follow them into either editor. The same session works across desktop and [the web IDE](https://apps.clung.us/ember/). After **Start sharing**, wait for **Connected via relay** and select **Copy invite link**. Open it in a browser or paste it into **Join with link** in another desktop app. The connection uses the existing encrypted HTTP relay, Yjs-compatible Yrs updates, participant navigation and local undo. The desktop client has no direct WebRTC transport. Peer positions highlight rows. Shared sessions require explicit builds. Guests can fork before leaving. Links grant edit access to every workspace file. If the host or relay drops out, leave the editor open. It retries automatically and merges edits when the host returns. Unsynced guest edits live in memory. Fork before leaving or reloading to keep a copy.
* **Chat** opens in a resizable sidebar on the right. Close it to restore the CPU inspector. Choose **Sign in to Ember** and finish in your browser. Chat and Lab share a 24-hour session that survives restarts when the OS credential store is available. Switching workspaces clears the conversation and keeps you signed in. Signing out of either panel ends the session for both. A custom HTTPS or loopback RelayPool endpoint uses separate credentials under the settings gear.
* **Ask and Agent** use [pi-rs](https://github.com/jhead/pi-rs) to run tools until the answer is complete or you select Stop. Interim replies, public reasoning summaries and tool activity appear as the model works. Both can list, read and search workspace files and look up references. Only Agent can edit or create files, compile snippets, build projects and run programs in an isolated simulator. The simulator skips peripheral scripts and limits runs to one million instructions. The app includes the [Pi license](assets/pi-rs-LICENSE), available via `ember-ide --pi-license`.
* **RTL checks in Agent** use Verilator on desktop. Ask to lint, simulate a specific module, or run an assertion testbench. The check stages current workspace files in a temporary directory. Only approve code you trust. Verilator and generated programs run with your account’s permissions. Browser and guest sessions cannot run these tools.
* **Reasoning effort** applies to both Ask and Agent. Ember sends the selected effort to RelayPool’s Responses API on every step. Auto leaves effort unspecified. Custom relays must support `/models` and `/responses`. The desktop sends self-contained requests with storage disabled. A failed request stops and restores your question if you have not started a new draft.
* **Workspace context** gives both modes open tab names, build diagnostics and a compact project listing. Each message takes a fresh snapshot of the workspace, including local HDL files and unsaved edits. Both modes fetch source on demand. Separately loaded example designs stay outside the workspace. **Agent writes directly** to your workspace, including local files on disk. Use Undo in a changed file to revert an edit, then Save to update the file on disk. Choose **Ask** for a read-only conversation.
* **Model** and **Reasoning** are next to the composer. Search the model list or add a custom model ID in settings. Use Enter to send and Shift+Enter for a new line.
* **Updates** check stable GitHub releases at launch. Choose **Save, update and restart** to reopen the current folder or saved workspace after the update. End sharing and fork temporary workspaces first. Check [RELEASE.md](RELEASE.md) for the tagging, trust and signing model.

Desktop-specific behavior and performance still need testing on physical machines, including Wayland desktops. For comparisons, use the same workspace, clock rate, build mode and visible device panel. Measure cold launch, steady idle and sustained simulation separately.
