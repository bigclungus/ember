# Ember IDE changelog

## 0.1.36

- Browse RAM and ROM at the waveform cursor in **RTL → Memory**. Select a traced array from Inspect, jump to an index, view words, bytes, bits, decimal or ASCII, and double-click a cell to see its waveform.
- Choose **FPGA → Configure Firmware…** to pin an Ember or ASM program in `fpga.toml`. **Build & Flash** compiles it into `firmware.hex` for 8, 16 or 32-bit memories, regardless of the active tab.
- Find Restart and Loop beside the other simulation controls. The edge icons now mirror each other and the file tab strip is reserved for tabs. Software history sits below the tabs.

## 0.1.35

- Open **Share** in Software or RTL to edit the same workspace with desktop and browser peers. Follow a collaborator into an HDL tab, see their cursor and undo your own edits.
- Keep Verilog, SystemVerilog, headers and memory images together with Ember, assembly and configuration files in searches, chat, forks and ZIP archives.
- In a desktop project folder, ask **Agent** to lint a design, simulate a module or run a SystemVerilog testbench with Verilator. Review and allow each local check before it runs.

## 0.1.34

- Browse Software, RTL and Project files together in Explorer. Selecting a file switches editors, with one shared tab strip. Expand **RTL Design** in Explorer to navigate hierarchy, modules and breakpoints.
- Open **Tests** from the beaker in either mode. Choose **Run all** to run the current edits, inspect failures and jump to source.
- See newly added folders, HDL files and unsaved RTL edits in chat. Agent can edit local HDL, and Ask stays read-only.
- Build nested RTL designs with workspace-relative includes and memory images. Newly added RTL files join the open design automatically.
- Follow synthesis, place and route, packing and programming in the status bar. The Lab tab retries an initial temporary status failure without repeating device commands.

## 0.1.33

- Watch the Tang Nano’s HDMI output in **RTL → Lab → HDMI** at up to 30 fps. Video runs independently of UART and board control, skips stale frames on slow connections and reconnects automatically. Snapshot-only hosts still work.

## 0.1.32

- Keep the toolbar steady when switching between Software and RTL. Share workspace stays in Software, and both modes show available updates in the status bar.
- Resize the RTL bottom panel once for Waveforms, Console, Tests, Hardware and Lab.
- Restore the shared Chat and Lab sign-in from the operating system’s credential store after restart. The original 24-hour expiry still applies.
- Open HDMI in Lab before the first frame arrives. The viewer reports capture problems and retries automatically without needing control of the board.

## 0.1.31

- Sign in once from Chat or Lab in Ember desktop. Both use the same 24-hour session, even when switching workspaces. Each workspace still starts with a fresh chat.
- Sign out from either panel to disconnect both. Private relay and board profiles stay separate, and the shared board keeps its usual reservation timeout.

## 0.1.30

- Work on Ember, ASM and Verilog in one desktop window. Use the shared file tree, tabs and Quick Open, or press Ctrl+Tab to switch between Software and RTL. Each debugger keeps its state.
- Use **Build & Flash** to compile the current software, stage the ROM image, synthesize, route, check timing, pack and load the reserved Tang Nano 20K into SRAM. Check the design and pins before confirming. Persistent flash stays intact.
- Sign in through the browser from **RTL → Lab** to reserve the shared board and use the live UART. The shared service address is built in. Self-hosted labs can override it in settings.

## 0.1.29

- Open Latch from **FPGA → RTL Workbench** in the current local folder. Edit Verilog and SystemVerilog, run Verilator testbenches and inspect live I/O, breakpoints and waveforms independently of the software CPU debugger.
- Export an Ember or ASM build as a ROM image. Synthesize and route a Gowin design, check timing, pack it and load it on a Tang Nano 20K from the IDE.
- Reserve a shared board in **Board Lab and UART**, watch serial output, queue for control, reset, program SRAM or send firmware to a compatible bootloader. The Linux host can opt in to persistent flash and HDMI capture.
- Try **Open Tang Nano 20K UART probe example** from the RTL command palette. FPGA tools and the USB host service are installed separately.

## 0.1.28

- Keep Ask and Agent working across tool calls when a relay returns extra response metadata or splits a reasoning item across stream events.
- If the relay rejects a tool continuation with HTTP 400, retry it once without provider state. Completed tools and edits stay in place.

## 0.1.27

- Ask can now list, search and read workspace files and look up Ember references through the same pi-rs loop as Agent. Only Agent can edit, build or run code.
- Both modes start with a compact workspace index and fetch source as needed.
- Match the top and bottom of the web editor, fullscreen chat and expanded panels to the browser background on iOS.

## 0.1.26

- Run chat on the same pi-rs agent loop, OpenAI Responses stream parser and workspace tools on desktop and web.

## 0.1.25

- Share the GPUI chat, hardware editor and live device views across the desktop and browser.

## 0.1.24

- Updates the embedded Ember compiler to the sources for emberc 0.1.8 at ae347ff7c1e3.

## 0.1.23

- Browse local file history, compare revisions and restore an earlier version as a new edit.

## 0.1.22

- Updates the embedded Ember compiler to the sources for emberc 0.1.7 at 38b9d44f245b.

## 0.1.21

- Updates the embedded Ember compiler to the sources for emberc 0.1.6 at 191b4a08bcb0.

## 0.1.20

- Keep shared workspaces open through temporary connection loss and merge edits when the host returns. An explicit Stop sharing still ends the session.

## 0.1.19

- Updates the embedded Ember compiler to the sources for emberc 0.1.5 at 42047cfd8e14.

## 0.1.18

- Fit search, command, file and other prompts to narrow screens. Scroll through all matches with the query and close button in reach.

## 0.1.17

- Updates the embedded Ember compiler to the sources for emberc 0.1.4 at 6b45f3d84740.

## 0.1.16

- Hide or restore the left activity bar from the toolbar, View menu or command palette. Ember remembers the setting separately from Explorer.
- Swipe the web toolbar on small screens to reach the extra debugger controls. The activity bar toggle stays at the top left.

## 0.1.15

- Updates the embedded Ember compiler to the sources for emberc 0.1.3 at 9c1d098d9708.

## 0.1.14

- Show the compiler error on an underlined name without a second documentation tooltip covering the message.
- Reuse the same selection tracking for incoming shared edits on desktop and in the browser.

## 0.1.13

- Wrap a selection with brackets, parentheses, braces or quotes. Use Ctrl+/ or Command+/ to toggle line comments.
- Completions preserve the path before :: and filter suggestions using the module, imports, local scope, expected type or receiver. Ctrl+Space opens suggestions.
- Typing keeps a running or paused program intact. Step and Continue use the loaded code. Stop and run again to load edits.
- Idle checks wait for a typing pause and update diagnostics without switching panels or rewriting Output.
- Explorer checks for existing destinations on disk before renaming folders on Windows.

## 0.1.12

- Right-click an Explorer file or folder to open it, create files and folders, copy relative paths, rename or delete. Source files can also be set as the build entry.
- Desktop folder operations check for unsaved changes, external edits and hidden files. Deleted nonempty local folders move to Ember's Trash directory.
- The web IDE at [apps.clung.us/ember](https://apps.clung.us/ember/) now uses the desktop editor and debugger. Older workspaces and shared links remain available in [Classic](https://apps.clung.us/ember/classic/).
- Agent mode edits directly with per-file undo, streams tool activity and can continue until completion or Stop. Choose Save, update and restart for subsequent desktop updates.

## 0.1.11

- Agent mode uses tools until the task finishes or you press Stop. The activity feed shows interim replies, tool activity and public reasoning summaries when provided.
- Workspace context includes open tabs and a compact file listing. The agent reads files and searches on demand and can build or run the selected project on an isolated CPU.
- Agent edits apply immediately. Local folders use the same conflict checks as Save. Use Undo in the affected file to revert a change. Ask mode has no write tools.
- The GPUI browser preview now shares the CPU inspector, with registers, stack frames, variables, memory pages and breakpoint navigation.

## 0.1.10

- Choose **Update to…** and confirm **Save, update and restart**. Ember verifies the download, exits, installs and reopens your workspace. The new updater handles subsequent upgrades once this version is installed.
- Linux system packages request administrator approval through polkit. If installation fails, Ember reopens and offers a manual command when possible.
- Select and copy text in Output. A manual package command also has a copy button in the panel.
- The compiler now reports independent errors in unused generic functions.
- A separate GPUI browser preview shares the desktop editor, Explorer and language tools at [ember/next](https://apps.clung.us/ember/next/). The existing browser IDE is still available.

## 0.1.9

- Local folders now pick up file and directory changes from disk automatically, including edits to clean tabs. Use **Refresh Folder** to rescan manually.
- Explorer shows empty folders. Create nested directories with **New Folder** (Ctrl+Shift+N or Command+Shift+N). Named workspaces and ZIP exports retain empty folders.
- **New File** creates files on disk immediately in local folders. You can rename saved files or permanently delete them after confirmation.
- Unsaved edits survive external changes and deletions. Conflict indicators appear in tabs and Explorer. Export a copy before choosing **Reload Active File from Disk** to discard local edits.
- Automatic refresh pauses while sharing. Hosts can confirm a refresh before sharing external changes with collaborators.

## 0.1.8

- Added multi-project workspaces using `ember.workspace.toml` in the desktop IDE, web IDE and CLI.
- Added workspace creation and project selection to Dependencies, including library entries for tests.
- Added local Git overrides for direct and transitive dependencies, including legacy repository directives.
- Preserved project-specific manifests and locks when switching between workspace members and standalone projects.
- Unified types for aliases of the same Git commit while keeping types from different commits distinct.
- Made go to definition open editable sibling sources and refreshed diagnostics when those sources change.
- Added matching TOML completions and hover help for workspace, package, lock and board files in both editors.
- Added `emberc --workspace` and workspace-root discovery for builds and tests.
- Reduced temporary storage for eligible constructors, aggregate returns and inline callbacks by writing directly to the destination.
- Added workspace, compiler and TOML tests plus a check that web and desktop Agent tool arguments stay compatible.
- Documented multi-project setup, overrides, standalone builds and destination forwarding.

## 0.1.7

- Moved native Agent turns, tool validation and tool dispatch to [pi-rs](https://github.com/jhead/pi-rs) with Ember’s five workspace tools and a six-request limit.
- Switched Ask and Agent to the Responses API and kept the selected reasoning effort across tool calls.
- Enabled Responses through the Pocket ID relay while retaining the existing web and older desktop routes.
- Preserved encrypted reasoning, ordered function calls and matching tool outputs across stateless requests.
- Prevented partial or failed streams from dispatching tools.
- Ensured every tool call gets a string result even when the output budget runs out.
- Added request size checks and clearer errors for invalid tool calls and rejected relay requests.
- Added a dismissible failure notice and marked incomplete replies.
- Restored failed questions to an empty composer without overwriting a newer draft or automatically resending.
- Added tests for tool permissions, effort handling, multi-step responses, cancellation, single-request failures and draft recovery.
- Included the Pi license in the executable and updated the chat and installation guides.

## 0.1.6

- Matched the web IDE’s Ember Coal syntax colors, editor background, selection, caret, active line and line numbers.
- Aligned native highlighting with Monaco for Ember, assembly, inline assembly, peripheral TypeScript and TOML.
- Added three cycling colors for nested brackets, ignoring brackets in strings and comments.
- Updated folding and incremental highlighting so edits above the viewport update visible code.
- Added Preferences → Color Scheme with Ember Coal, Dusk, Glacier and High Contrast.
- Added a Preferences shortcut (Command+Comma or Ctrl+Comma), menu item, activity bar gear and F1 command.
- Added live previews for source and Live ASM. Use arrow keys to preview, Enter to save locally across workspaces or Escape to cancel.
- Replaced red breakpoint rows with gutter dots and added status feedback when toggling a breakpoint.
- Restored the debugger’s current instruction arrow in the gutter.
- Split Linux Actions downloads into independent tar.gz, Debian, Arch and Fedora artifacts from a single Rust build.
- Added a Debian package for Ubuntu and Debian desktops.
- Added a Fedora RPM.
- Switched portable Linux updates to tar.gz. This release also includes a compatibility ZIP so older portable copies can update.
- Added verified package downloads and copyable apt and dnf commands alongside the existing pacman update flow.
- Made Linux package detection work when the system skips installing documentation.
- Updated the Linux one-liner to select apt, dnf, pacman or a per-user installation and check the selected download.
- Added CI installation and binary comparisons for the Linux packages.
- Added checks for Monaco color parity, tokenization, preferences, breakpoint rendering, package selection and safe archive replacement.
- Updated the workbench screenshot and installation guides.

## 0.1.5

- Moved Chat into a resizable right sidebar. Close it to restore the previous CPU inspector layout.
- Made Ctrl+I or Command+I toggle Chat without changing the bottom panel.
- Made Pocket ID sign-in the primary action and moved custom relay setup behind the settings gear.
- Added a searchable model dropdown next to the composer. Custom model IDs added in settings join the same list.
- Added a reasoning effort dropdown next to the model.
- Removed model counts and relay URLs from the conversation.
- Replaced the context selector with workspace context for every request, including when no editor is open.
- Included bounded excerpts from multiple files, with priority for the active file, plus build diagnostics.
- Added a preview of the workspace excerpts that will be sent.
- Added editable starter questions and separate Ask and Agent controls.
- Added selectable Markdown and styled conversation turns with copy actions for replies and code.
- Adapted the proposed-edit review to the sidebar with explicit discard and apply actions.
- Matched the web client’s JSON content type for relay requests.
- Clarified how to reconnect when Pocket ID rejects a session.
- Added tests for resizing Chat, restoring the inspector, model and reasoning choices, workspace excerpts and relay requests.

## 0.1.4

- Fixed macOS updates rejecting signed apps. If you see “Application signature mismatch”, quit Ember and replace Ember.app once with the [new Mac build](https://github.com/bigclungus/ember/releases/download/ide-v0.1.4/Ember-macos-arm64.zip).
- Fixed native sharing getting stuck on “Reconnecting” so web and desktop users can edit together.
- Added specific messages for expired invitations, relay errors and connection retries.
- The sharing indicator now turns green only when connected.
- **Copy invite link** now appears once the relay confirms the session.
- Added **Outline** for jumping to symbols in the active file.
- Pinned **Outline** and **Dependencies** to the bottom of the sidebar. Both start collapsed and expand independently.
- Updated the desktop README screenshot to show the new sidebar.
- Added a shortcut in Dependencies to create or open ember.toml.
- Outline follows unsaved edits and indexes extension methods without rebuilding the other open tabs.
- Removed the toolbar Save button. **⌘S** and **Ctrl+S** still save the active file.
- Added space between the Ember logo and the macOS window controls.
- Added a release check that installs a signed Mac update and rejects tampered resources or a mismatched bundle ID, signing team or version.
- Added a regression test for the JSON header required by the sharing relay.
- Added an opt-in test for two-way edits and participant presence between the native and web clients.
- Replaced repeated installation instructions in release notes with a change list and component versions.
- Added a [one-line Linux installer](https://github.com/bigclungus/ember/blob/ide-v0.1.4/ide/LINUX.md#install-or-update-in-one-command) with checksum verification, pacman on Arch and per-user installation elsewhere.
