# Latch user guide

The [Ember RTL editor](../README.md) runs inside Ember desktop. Shortcut examples use macOS notation. On Linux and Windows use Ctrl for ⌘ and Alt for ⌥.

## Running Latch

Open a local folder in Ember and select an HDL file in Explorer, or click **RTL** in the title bar. Press **F1** to see RTL commands. Use **Ctrl+Tab** on any platform to return to **Software** and back. Both sets of tabs stay open.

In **RTL**, expand **RTL Design** in Explorer to see the hierarchy, modules and breakpoints below the workspace tree. The files icon and **⌘1** toggle the entire Explorer in either mode. The inspector shows signals and the bottom panel offers Waveforms, Memory, Console, Tests, Hardware and Lab. **Run** plays the trace and **F10** advances one edge. Return to a software tab to use the CPU debugger with its own breakpoints and memory.

Simulation uses the local Verilator 5 installation, Make and a C++ compiler (on macOS, install the Xcode command line tools). To install Verilator with Homebrew, run `brew install verilator`. Latch checks `PATH`, both standard Homebrew locations and MacPorts. For a custom installation, set `LATCH_VERILATOR` to the executable's absolute path when launching from Terminal.

**Run only trusted HDL.** Latch compiles a native executable and runs it with your account's permissions. Temporary build directories provide no security isolation.

Choose **Open counter example** from the RTL command palette. Press **F10** to advance one rising edge. Switch `en` low and step again to see the count hold. Press **⇧⌘R** to return to time zero with your current input overrides. Use **Release** in Live I/O to clear them.

## Editor and navigation

- **⌘←** goes to the first non-whitespace character. Press it again to reach the left edge. **⇧⌘←** extends the selection.
- Rest the caret on a name to highlight references. Hover for a declaration or a short explanation of a common keyword. **⌘-click** or **F12** jumps to the definition, including module names and named ports in other project files. **⌥⌘←** and **⌥⌘→** move through jump history.
- Type to get suggestions, or use **⌘I** for an explicit list. Choose with the arrow keys, confirm with Tab or Return, and dismiss with Escape. The editor uses local syntax trees. Complex generated names, preprocessing and elaborated types can be ambiguous.
- Type an opening parenthesis, bracket, brace or double quote around a selection to wrap it. Backspace removes an empty pair. Single quotes remain available for Verilog literals.
- Return indents module bodies, blocks and continued port lists. **Format Document** applies two-space indentation and spacing to the active HDL file. It preserves line breaks so breakpoint locations stay stable. Undo the edit with **⌘Z**.
- Drag a panel boundary to resize the panel. Double-click the inspector divider to reset its width. The RTL session remembers inspector width, bottom panel height and loop mode.

## Projects and simulation

- Open a folder with **⌘O** for a multi-file design. To embed software, open the common root containing the Ember or ASM files and the HDL. For a standalone design use the RTL command **Open file or folder…**. Opening one file loads only that file. **⇧⌘N** creates a project with a starter `top.sv`.
- Expand **RTL Design → Modules** in Explorer. Click a name to navigate without changing the running design. Click its target icon to set the simulation top and build, or use **F1 → Select top module…**. Build and lint save edited files first.
- Hierarchy shows scopes in the built trace. Fold a branch using its chevron. Click an instance to filter Inspect to its signals.
- For an RTL top, Latch supplies a 10 ns clock to recognized clock ports such as `clk`. Common resets start asserted and release at 12 ns. Enables start high. The unmodified counter example also drops `en` from 42 to 62 ns.
- Live I/O accepts decimal, `0x` hex and `0b` binary values on supported packed inputs up to 64 bits. Changing an input reruns the model with that override starting at the cursor, after any simultaneous edge. **F1 → Release input overrides** restores the default stimulus.
- Select a testbench top for custom timing, multiple clock domains, wider inputs and assertions. The Console shows build errors and testbench output. Set the simulation length long enough to reach the last check.
- Run plays the recorded trace. **⌥⌘R** toggles looping. Each wrap starts a fresh pass from time zero with your latest manual switch settings. Internal registers follow the design's startup behavior each pass. Input changes refresh the simulation and resume playback if it was running.
- F9 toggles a breakpoint at the caret. Playback pauses on hits from Verilator's line and branch coverage. Several lines may share one coverage point, and a line without coverage cannot stop playback. The editor highlights a covered statement at the preceding edge.

## Tests

Use the beaker or **Tests** beside Waveforms to open the panel. **Run all** starts the suite and **⌘U** runs the selected testbench. Latch looks for modules without ports that supply stimulus or instantiate a design. Automatic selection favors a bench that instantiates the simulation top. Use the picker to choose any module explicitly. The flask next to a detected bench in **Modules** selects it here. **F1 → New testbench…** creates a blank timed module with a finish statement.

- **Run test** uses the current editor contents, including unsaved changes. **Run all** runs the selected bench and the other discovered benches. The project files, interactive top, input settings and waveform trace stay in place.
- **Auto** is off by default. Turn it on to run the selected test immediately and after about a second without edits. Runs are serialized, and obsolete results are discarded. Auto resets on project open.
- Click a check to jump to its line. Counts show individual executions and the number of sites never reached. Latch instruments direct assertions and common conditional `$fatal` or `$error` guards. Macro-generated and nested checks may not receive individual counters.
- A failed check or reported failure fails the run. An expired simulation with pending events, unexecuted checks, or a run with no measured checks is marked **Incomplete**. A bench without measured checks can report success by printing a line beginning with PASS and calling `$finish`. Increase the cycle count if the test needs more time.
- Tests skip waveform generation. To inspect the timing of a testbench, select it as the simulation top and build.

## Hardware

Open **Hardware** in the bottom panel with **⌘3**. It works independently of the simulation top, live inputs, testbench and trace.

To build and program a Tang Nano 20K in one pass, complete **Setup** and **Pins** below, then follow [Build & Flash](#build--flash-and-uart). For separate control over each stage, follow all six steps.

1. In **Setup**, enable hardware, then choose a device, board profile if available, RTL top and target clock in MHz. A new generic target starts at 50 MHz. Set the actual clock or load the board profile before evaluating timing.
2. Press **⌥⌘B** to synthesize. Latch uses the local Yosys SystemVerilog frontend and maps the design to Gowin primitives. It takes a private snapshot of the current editor buffers, including unsaved changes. Detected unrelated testbench declarations are excluded. Some valid simulation-only SystemVerilog cannot be synthesized.
3. In **Pins**, map each port bit and I/O standard using the selectors, paste Gowin CST, or import a .cst file. Imported constraints are copied. The original file is untouched. The editable text and table stay in sync. **Save as…** exports a working CST. Pin ownership, bank conflicts, package limits and missing assignments are checked before routing. Always confirm actual wiring and voltages against the board schematic.
4. Press **⇧⌘B** for synthesis followed by placement and routing. Toggle **Place & route** to choose what runs on the next build. **Auto** builds after about a second of inactivity, coalesces edits and ignores obsolete results. It starts off each time you open a project.
5. **Results** shows mapped logic and resource use. **Issues** lists hardware errors and warnings by build stage, with errors first. Click a source location to jump to the corresponding line. In **Timing**, inspect frequency, slack and critical path segments. Follow source links to the relevant lines. Results depend on the clocks nextpnr can analyze. Untimed and asynchronous paths are not proof of meeting a clock requirement.
6. **Outputs** lists the generated netlist, reports, routed SVG, SDF and logs when available. These files are temporary. Save anything you want to keep before rebuilding. **Pack .fs…** asks for a destination and uses Apicula to generate a bitstream from the current successful, fully constrained route. A stale result or failed timing check blocks export. Use **Pack → Lab** to prepare the same design for a [reserved physical board](../../../lab/README.md). Select a programming mode and confirm in the Lab tab.

### Build & Flash and UART

1. For a CPU project, [connect the ROM](../../../docs/firmware.md#example-memory) and pin the firmware entry in **FPGA → Configure Firmware…** or select the Ember entry or ASM tab in **Software**. Return to **RTL**. A standalone hardware design such as the UART probe can skip this step.
2. Open **Lab** with **⌘4** and select **Sign in**. The shared lab opens `auth.jxh.io` in your browser for OpenID Connect sign-in. Complete it within five minutes and return to Ember. The panel connects automatically. Chat and Lab share this session for up to 24 hours, including across restarts when the OS credential store is available. Signing out from either panel ends it for both. If you already signed in through Chat, go straight to the board controls. For a private board, see [standalone lab setup](../../../lab/README.md#connect-an-ide-to-a-standalone-lab).
3. **Take control** or **Join queue**. You can read serial output or open **HDMI** without taking control. The preview waits for the [host capture](../../../lab/README.md#optional-live-hdmi) and retries automatically. Only the holder can transmit, reset or program. Wait for control before starting a build for the board.
4. Click **Build & Flash** in the toolbar. For a mixed project, Ember compiles and stages the [current software image](../../../docs/firmware.md) independently of the software CPU. Verify the endpoint, top, clock and firmware details. Confirm to synthesize, route, check timing, pack and load SRAM once. A failed or missing timing result stops the load. The command leaves persistent flash intact.
5. Follow progress in **Hardware**. To prevent programming while the tools run, choose **Lab → Cancel Build & Flash**. Once the transfer starts, wait for completion. Ember shows the UART console in **Lab**. Check the baud rate and line ending before sending. Everyone connected can read the output.
6. **Release** the board when finished, then **Sign out**. Idle reservations expire after ten minutes.

### Boards and devices

The initial device catalog supports GW2AR-LV18QN88C8/I7 and GW2AR-LV18QN88C7/I6. The QFN88 resource table is based on [Gowin DS226E](https://cdn.gowinsemi.com.cn/DS226E.pdf#page=11). The package pin map and GW2A-18C routing family come from [Apicula](https://github.com/YosysHQ/apicula/wiki/Nextpnr%E2%80%90Himbaechel-Gowin). General-purpose pins are covered. Dedicated memory interfaces, shared configuration pins and board-specific peripherals can require additional vendor constraints.

In **Board**, drag the divider to resize the profile and pin list. Double-click it to restore the default split. **Board → Save as…** stores reusable pin labels, clock, part and constraints. Projects remember the selected device and board settings by project path and keep a separate working CST for each hardware top. Profiles live in the Boards directory in the Latch data folder and project settings in the adjacent Hardware folder. **Apply matching names** fills only compatible unassigned port names and leaves the rest unchanged. See the [board library guide](../Boards/README.md) for the external example profile and JSON format.

### Hardware tools

Simulation and editing can run without the FPGA tools. Hardware uses a local Yosys with synth_gowin, nextpnr-himbaechel with Gowin chip databases, and gowin_pack. To set up a new Apple Silicon Mac with Homebrew, run

~~~sh
brew install yosys
./setup-hardware.sh
~~~

The installer checksum-verifies a pinned [YosysHQ OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build/releases/tag/2026-12-31) release, installs the Gowin routing and packing subset under Latch's Tools folder, and retains upstream license notices. It leaves existing installations alone. A local copy of the pinned archive may be passed as the first argument. For another toolchain, use LATCH_TOOLCHAIN or individual absolute executable paths in LATCH_YOSYS, LATCH_NEXTPNR and LATCH_GOWIN_PACK. Hover over a tool in Setup to see the executable in use.

## Waveforms

Drag across the diagram to seek. Option-click to set a reference and read the time difference. Click the difference to clear it. Shift-drag to pan, ⌘-scroll to zoom around the pointer and scroll vertically through signals. Drag the divider beside Value to resize the labels.

Use **Inspect** to choose visible signals and pin a signal to the board. Unpacked arrays start collapsed. Arrays over 128 entries split into groups of 64. Filter by name or index to find a word directly.

The Waveforms filter searches displayed signal paths. Click the pin beside a name, then **Pinned** to isolate those tracks. Text filtering and pinned-only mode work together. Pins follow signal paths through rebuilds of the same top. Click a bus chevron to expand its bits. Cycle the radix through hex, unsigned decimal, signed decimal and binary. The signed view interprets buses as two's complement.

**Import VCD** opens a trace for playback without interactive inputs or source breakpoints. **Export VCD** preserves the trace's original timing precision.

## Memory

After building a simulation or importing a VCD, open **Memory** next to **Waveforms**. Choose a traced array by its hierarchical path, or use **Open in Memory** beside an array in **Inspect**. The grid reads the same timestamp as Waveforms. Step forward or backward in the top bar or click the time to jump. Double-click a cell to see its waveform.

Each address is an HDL array index. Use the arrows to page through 64 elements at a time. Click the index between them to go directly to a decimal or hex index, or enter a multidimensional index such as `[2][7]`. Sparse and multidimensional arrays show the actual index for every entry. **Words** displays hex at the declared signal width. **Bytes** and **ASCII** show each word from the most significant byte first. **Bits** preserves individual X and Z states. **Signed** uses two’s complement.

This is a read-only view of signals present in the trace. An optimized-away array or one excluded by the simulator's trace limits won't appear. For a RAM initialized from a software build, [configure and export firmware](../../../docs/firmware.md) before running the simulation.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| ⌘1 | Toggle Explorer |
| Ctrl+Tab | Switch between Software and RTL on all platforms |
| F1 · ⌘K · ⌘P | Commands · RTL commands · quick open |
| ⌘S · ⌥⌘S | Save · save all |
| ⌘F · ⌃G | Find · go to line |
| ⌘I · ⌘/ · ⇧⌘I | Completion · toggle line comments · format |
| ⌘-click or F12 · ⌥⌘← · ⌥⌘→ | Definition · back · forward |
| ⌥⌘R · ⇧⌘R | Toggle loop · restart with held inputs |
| ⌘U · ⇧⌘U | Run testbench · run all testbenches |
| ⌘4 | Board lab and UART |
| ⌘3 · ⌥⌘B · ⇧⌘B | Hardware · synthesize · synthesize and route |
| ⌘L · ⌘B · ⌘R | Lint · build · run or pause |
| F9 · F10 · ⇧F10 | Toggle breakpoint · next edge · previous edge |
| ⌘= · ⌘− · ⌘0 | Zoom in · zoom out · fit trace |
| ⌘1 · ⌘2 · ⌘J · ⇧⌘F | Explorer · inspector · bottom panel · focus editor |

On keyboards with media controls, hold Fn for F9, F10 and F12.

## Data and limits

- Latch stores `session.json` and editable examples in the Latch folder under Ember’s local data directory. Set `LATCH_HOME` to choose another location. Example files are created only when missing.
- Projects accept up to 300 UTF-8 files of 4 MiB each. Latch compiles `.v` and `.sv` sources together and skips unrelated files it identifies as testbench-only during simulation. Lint checks the whole project. It also opens `.vh`, `.svh`, `.mem`, `.hex` and `.binmem` files. Use literal relative paths for `$readmemh` and `$readmemb` so Latch can stage the images.
- Simulation length is 1–10,000 units of 10 ns, even with a custom testbench. A run can finish early through `$finish`. The model must have 1 ns or finer precision. The viewer shows the final value in each nanosecond.
- Use letters, numbers and underscores in HDL filenames for line breakpoint coverage. Interactive builds request array tracing up to 4,096 entries, subject to Verilator optimization and trace limits.
- VCD files are limited to 64 MiB and 8,192 digital signals, with additional limits on decoded data and event count. Bus expansion supports up to 4,096 bits. Decimal display falls back to hex above 256 bits.

## Building from source

Follow the [Ember desktop build instructions](../../README.md#build-from-source). For the RTL tests run `cargo test --locked --manifest-path ide/Cargo.toml -p ember-latch` from the repository root. Linux tests use Python 3.10+ for the lab protocol. The full toolchain exercises require Verilator and the Gowin tools to be installed before running tests.
