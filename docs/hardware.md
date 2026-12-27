# Boards and devices

The board defines which peripherals are attached to [EmberCPU](cpu.md). Programs access them by reading and writing memory at the addresses configured on the board.

[Starter board](#starter-board) · [Peripheral SDK](#typescript-peripheral-sdk) · [Text720](#text720-register-map) · [Keyboard driver](#keyboard-driver) · [Interrupts](cpu.md#interrupt-entry)

## Configure a board

The IDE asks for confirmation before running TypeScript peripherals. Only run device code you trust. It can access the network and site storage.

Open **Hardware** from Explorer or the circuit board icon. The board opens in a tab beside your source files. Choose a device or memory bank in Explorer, or use the component picker above the board. Switching tabs keeps the selected component and its draft settings. For a TypeScript peripheral, use **Open** in its settings to jump to the source file.

The workspace root file `board.toml` defines the simulated hardware. Click it in Explorer to open Hardware. Choose **Source** to edit TOML directly and **Visual** to preview the same draft. Use **Apply** or **Save board** to commit it. Source saves preserve comments and formatting. Changing settings visually can rewrite the file, and the IDE asks before discarding custom formatting. Invalid TOML stays in Source with an error. If a folder opens with a broken board, repair and save it before running. **New workspace** starts without a board or devices. Use the circuit board icon to create one. The welcome example includes its own board file.

Older browser projects migrate to TOML. A local folder with only `board.json` can still load it. **Save board** writes `board.toml` and leaves the old JSON untouched. If both exist, only TOML is loaded. Remove the old file from Git once you have verified the migration.

For Git, commit the root `board.toml` alongside the Ember source and any TypeScript peripherals. The version 1 TOML records the clock, I/O boundary, peripheral paths, parameters, address windows, IRQ assignments, memory banks and port connections. A path like `/devices/counter.ts` starts at the workspace root. Each device's TypeScript file defines its registers and behavior. Save those files too. Live CPU and memory contents are excluded. Ember and EmberASM programs use the board’s register addresses. Importing a driver cannot add devices. To update older programs, replace source declarations with register accesses. Use GPIO pins for switches and lamps, read queued keyboard events and write display cells as words.

- **Overview** shows CPU addresses, device memory ports and interrupt lines. Select a row or either end of a connection to edit it. On phones, the component picker above the editor replaces the sidebar.
- **Add hardware** lists device templates, memory and workspace peripherals. Choosing a template and saving creates a new TypeScript file, even when another instance exists. **Save & open TypeScript** takes you directly to that file. Select an existing file instead to share its definition across instances. Select a device to assign its register address and optional interrupt line. Connect each memory port to a bank by name. The CPU writes a mapped bank at its base address. The device sees the same bytes starting at offset zero.
- **Register reference** shows the byte offset, CPU address, access mode and function of each register on the selected device. Expand rows for bit fields and reset values. The Text720 reference also shows the palette and both page addresses. The IDE reads literal TypeScript register declarations and their trailing comments without running the file.
- **Save board** or **Ctrl+S** in Hardware writes `board.toml` to a local folder. The IDE asks before including edits to linked peripherals. Running a demo leaves local changes unsaved. Save the board and the demo program separately to keep both.
- In the browser workspace, **Apply** saves the board alongside the browser files. **Board files → Export TOML** downloads a copy for a local project. Copy every linked TypeScript file to its matching path too. Older browser boards migrate into the browser workspace.
- A dot marks unsaved changes. **Revert** returns to the last applied board. **Clear board** followed by a save creates an empty board with default CPU settings and keeps your source files.
- **Examples** lets you inspect a preset or run it immediately. **Run keyboard demo** creates an assembly file and loads the starter board. Focus the keyboard and type letters. Esc releases focus.

## Starter board

The default board reserves the area from `0xE0000` up to the stack (or the end of memory without a stack). The board compiler stops the Ember heap at the start of that region. For smaller memory layouts move the I/O start and devices below the stack. Device registers take aligned, 32-bit word accesses. Byte transfers, unconnected addresses in that region and writes to read-only registers fault. Inspecting a register in the debugger does not consume a queued key. Address offsets below count bytes.

| Starter device | Base | IRQ | Registers |
| --- | --- | --- | --- |
| Keyboard | `0xE0000` | 1 | Read +0 to pop an event, +4 for status (bit 0 available, bit 1 overflow), +12 for queued count. +8 control bit 0 enables the IRQ, bit 1 clears overflow and bit 2 discards queued events. Full queues drop the incoming event. |
| Display | `0xE1000` | | +0 columns and +4 rows, +8 cursor index, +12 bit 0 shows cursor, +16 cell 0 then one word per cell in row order. Low byte ASCII, next two bytes RGB332 foreground and background (0 selects the default), bit 24 inverse, bit 25 underline. |
| GPIO | `0xE2000` | 2 | 32 pins. +0 levels, +4 output latch, +8 direction (0 switch, 1 lamp), +12 IRQ mask, +16 pending bits, +20 rising and +24 falling masks. Write ones to pending to acknowledge. |
| Timer | `0xE2100` | 3 | +0 and +4 ticks low and high, +8 interval, +12 control (bits 0 run, 1 repeat, 2 IRQ), +16 pending. Write 1 to pending to acknowledge. Set interval before enabling. Missed periods coalesce. |
| Speaker | `0xE2200` | | +0 frequency in Hz (initially 440), +4 bit 0 gate. Click **Enable audio** in the debugger. Output is muted when execution pauses or stops. |
| RTC | `0xE2300` | 4 | +0 and +4 Unix seconds low and high. +8 and +12 absolute alarm, +16 bit 0 arms, +20 pending. Write 1 to pending to disarm. Tracks browser time at refresh, with guest writes adjusting only this instance. |

Timers follow virtual time, one tick of the board clock per CPU step, including interrupt entry. Pausing freezes that clock. The starter runs at 50,000 virtual steps per second with a 1,000 Hz timer. Host speed and browser scheduling affect how fast the simulation runs. The RTC samples wall time separately.

## Poll the keyboard

```ember
fn main() {
  let keyboard = 0xE0000 as *Word
  let display = 0xE1010 as *Word
  loop {
    if (keyboard[1] & 1) != 0 {
      let event = keyboard[0]
      let key = (event & 255) as Uint
      if (event & 256) == 0 && key >= 4 && key <= 29 {
        display[0] = (65 + key - 4) as Word
      }
    }
  }
}
```

Run on the starter board and focus the keyboard. The loop checks the ready bit, pops a queued event and translates A through Z key presses into uppercase ASCII in the first display cell. It ignores releases.

## TypeScript peripheral SDK

The IDE expands presets and older board files into ordinary workspace files. This includes the keyboard, character display, GPIO, timer, speaker, RTC and Text720. No template is selected by the simulator at runtime. Edit the linked TypeScript, then run again. Removing a connection keeps its source file. Opening a local folder stages any migrated files for review. Save the board to write them.

- Import `settings` from `./sdk` to read the instance's numeric parameters from Hardware. A single definition may serve multiple instances with different settings.
- Use `buffer: { offset: 16, words: 480 }` for a contiguous word window after four registers. The renderer reads `snapshot.buffer`. Offsets are in bytes. Overlapping and out-of-range windows are rejected.
- Optional `controls` connect browser input and output. Set `keyboard: true` for key events, `switches: { pins: 'pins', direction: 'direction' }` for a bit panel or `tone: { frequency: 'frequency', enabled: 'enabled', wave: 'square' }` to bind audio to registers. The `status(regs)` callback supplies a line of debugger text.

**Hardware → Examples → Run 720p demo** creates a fresh `text720.mbr` and selects a 27 MHz virtual board. The Ember program fills the back page and requests a flip. The `frames` variable counts handled vblank interrupts. Assembly is confined to the interrupt wrapper and enabling interrupts. Expand the canvas or inspect registers and memory from the debugger. Snapshot reads have no device side effects.

Choose **Hardware → Examples → Counter in TypeScript** and save the board. This creates a commented `counter.ts` and selects a companion Ember program that polls the configured registers. Press **Run** to try it. Leave IRQ blank for polling. **Board files → Download SDK types** saves `sdk.ts` for an external TypeScript editor. The IDE transpiles individual modules on load and reports syntax errors. Only explicitly connected, approved files run. Trust them as site code with network and storage access. A worker separates execution from the UI and provides no security sandbox.

- Export one `definePeripheral` as default and import its helpers from `./sdk`. Register offsets are byte offsets. Use `rw32`, `ro32`, `wo32` or `w1c32` with offset and optional reset value. A single level IRQ per instance uses `irqLine()` and the boolean returned by `comb`.
- Return cloneable state from `initial`. Keep `comb` pure. It may override register reads and drive IRQ. `risingEdge` receives the previous state and registers plus writable copies `next` and `nextRegs`. Automatic register writes and write-one-to-clear masks already apply to the copies. Respond to `read`, `write`, canvas `input` (Y high 16, X low 16), or check `edges.has(name)` for a named `clock(hz)`. Coincident clocks commit together. Device logic runs only on events.
- Add a bank and wire the named `ramPort(16, minimumBytes)` or `ramPort(32, minimumBytes)` to it. `port.read(byteOffset, beatCount)` and `port.write(byteOffset, valueOrUint32Array)` enqueue DMA bursts. Each element represents one native beat. Collect completion with `port.take()` before the next request. It returns undefined while busy, then one Uint32Array. Use a separate port for each concurrent operation.
- Private memory has no CPU window. Mapped memory such as VRAM uses word accesses above I/O start. Shared memory aliases a guest RAM range below I/O start. The guest owns buffer allocation. CPU data transfers compete with DMA. Instruction fetches, stack operations and IRQ vector reads use internal RAM. One or two lanes grant one beat each per interval. Arbitration rotates per grant or gives fixed priority to the CPU, then devices in wiring order. Reads completing together see old data before writes commit in grant order. CPU memory requests resume on the cycle after the response. Wait states and hardware interrupt entry consume cycles without retiring instructions.
- `render(ctx, snapshot)` runs in a separate worker with copies of state, register values and attached memory. Repaint the whole canvas. Keep simulation state out of module globals. Presentation may skip snapshots. Virtual clocks do not depend on browser frame rate. Host throughput limits wall-clock speed.

**Ember bindings** in the running board downloads `hardware.mbr`. Include it once with `@!include(/hardware.mbr)` alongside the entry file. The generated `std::mmio::read32` and `write32` use existing inline assembly for one explicit word transfer per call. If your project defines `std`, merge the mmio module into that namespace. The generated `device0`, `device1` and subsequent modules follow SDK device order. For example, `device0::write_page(1)` queues a flip on Text720. Re-export after changing the map.

## Text720 register map

The preset uses 80 × 45 cells with 8 × 8 ASCII glyphs doubled to 1280 × 720. Two 7200-byte pages start at 0xE1000. Pack two cells per word, earlier cell low. Cell bits 0 through 7 select the glyph, 8 through 11 the foreground and 12 through 15 the background. The color table holds 16 RGB888 words. The model groups a 60 Hz frame into 24 active intervals and one blank interval. It fetches the selected page in a burst during blanking. An incomplete fetch holds the last image. This approximates scanout for driver development.

| Byte offset from 0xE0000 | Meaning |
| --- | --- |
| 0 | Bit 0 enables display, bit 1 enables cursor |
| 4 | Read bits 0 blank, 1 flip queued, 2 active page, 3 fetch missed |
| 8 | Cursor cell index, row first |
| 12 | Write 0 or 1 to queue a page for the next blank |
| 16 | Bit 0 enables vblank IRQ (line 1 on preset) |
| 20 | Bit 0 pending, write 1 to acknowledge |
| 24 | Vblank count |
| 64 through 124 | Palette entries 0 through 15 |

## Keyboard driver

Read DATA once per event. Bits 0 through 7 contain a USB keyboard usage ID. A through Z are 4 through 29, 1 through 0 are 30 through 39, Enter is 40, Backspace 42, Tab 43, Space 44 and right, left, down, up are 79 through 82. Bit 8 marks release. Bits 9 through 13 mark Shift, Ctrl, Alt, Meta and repeat. The keyboard keeps its interrupt pending while the queue has data. The browser supplies physical key codes where available. Software keyboards synthesize press and release for a limited set of text input.

Hardware IRQs and INT share the same writable vector words. For IRQ 1, the CPU reads the handler address stored at byte address 8 and jumps there. For IRQ n, store the address at `4 + 4 * n`. The lowest enabled pending line wins. Use a stack and enable interrupts after installing handlers. The Ember web board build leaves all 256 entries zeroed after a jump at address 0. A driver installs its own raw entry point with a function pointer store. Raw handlers must preserve the registers they use and exit with IRET. Ordinary functions return with RET and can be called by the raw handler.

```ember
asm fn keyIRQ() {
    @asm:push a, b, c, d, e, f
    call onKey
    @asm:pop f, e, d, c, b, a
    iret
}

fn onKey() {
    let event = *(0xE0000 as *Word)
    let key = (event & 255) as Uint
    if (event & 256) == 0 && key >= 4 && key <= 29 {
        *(0xE1010 as *Word) = (65 + key - 4) as Word
    }
}

fn main() {
    *(8 as *() -> ()) = keyIRQ
    *(0xE0008 as *Word) = 1
    asm { enableint }
    loop { asm { wfi } }
}
```

For EmberASM, lay out the table yourself. This example installs IRQ 1 at runtime, then reads one event per interrupt.

```asm
jmp start
@asm:data 0, 0
start:
  mov a, keyIRQ
  mov [8], a
  mov a, 1
  mov [0xE0008], a
  enableint
wait: wfi
  jmp wait
keyIRQ:
  push a
  mov a, [0xE0000]
  pop a
  iret
```
