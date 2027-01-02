# Build an FPGA firmware image

Open one local folder in Ember desktop containing both the software and RTL. For example, keep `os/main.mbr` or `boot.asm` alongside `rtl/memory.v` and `sim/tb.sv`. Switch between files in the tab strip or use **Ctrl+Tab** to switch between **Software** and **RTL**.

In the RTL memory module, load `firmware.hex` using [`$readmemh`](#example-memory). Ember stages the file for each tool, even if the module lives in a subfolder. The design determines where the processor sees those words. Check the reset address, memory map and capacity before trying to boot.

## Pin the firmware to a project

Choose **FPGA → Configure Firmware…** and confirm the new filename, or create `fpga.toml` in the root of the open folder. The IDE fills in the current entry. For a 16-bit memory, save the following settings and commit the file alongside the software and RTL.

```toml
[firmware]
entry = "os/main.mbr"
width = 16
```

Load the same generated filename in each design that uses this image.

```verilog
reg [15:0] store [0:255];
initial $readmemh("firmware.hex", store);
```

**Build & Flash** now compiles `os/main.mbr` even if the active tab is a different program. You can also pin an assembler source such as `boot.asm`. Use a path relative to the workspace root, with forward slashes. A missing source or an invalid setting stops the build. Without `fpga.toml`, Ember uses the selected software entry or active ASM tab and writes 32-bit words.

Match `width` to the array element size. It defaults to 32. One 32-bit word `0x04030201` becomes two 16-bit elements `0301`, `0403` or four 8-bit elements `01`, `02`, `03`, `04` in ascending address order. The array above holds 512 bytes. Increase its depth to fit larger programs. The setting affects the ROM initialization file only. The RTL still controls how the CPU fetches instructions.

## Build & Flash

Use this for a fresh software build and a temporary load on the [shared Tang Nano 20K](../lab/README.md). Install the [hardware tools](../ide/latch/README.md#install-the-tools-you-need) on the computer running Ember. You can leave the software CPU running or paused at a breakpoint.

1. [Pin the firmware entry](#pin-the-firmware-to-a-project) or select an executable Ember entry or ASM tab in **Software**. Open your HDL file in the same workspace.
2. In **RTL → Hardware → Setup**, enable hardware, choose the Tang Nano 20K (`GW2AR-LV18QN88C8/I7`), select the hardware top and set the clock. In **Pins**, verify the constraints against your board. The testbench and hardware top can be different.
3. In **Lab**, click **Sign in**, finish the browser prompt, then **Take control** or **Join queue**. Wait until you have control. Joining the queue never schedules a build.
4. Click **Build & Flash** in the toolbar or **FPGA** menu. Ember compiles the current software buffers, including unsaved edits, and exports the image. Check the board, top, clock and firmware details before confirming. The confirmation authorizes one load into volatile SRAM. Persistent flash stays intact.
5. Follow synthesis and routing in **Hardware**. A passing timing result is required. Ember packs the route, sends it to the reserved board and opens **Lab**. Check the UART for boot output and **Release** the board when finished.

The command uses the compiled load image. Debugger memory writes stay in the software CPU. It does not run Verilator or any testbenches. Use the manual workflow below to test the image before programming.

If the software changes during the build, the route becomes stale or the reservation changes, rerun **Build & Flash** after resolving the issue. Check **Hardware → Issues** and **Timing** for failures. During synthesis, routing or packing, **Lab → Cancel Build & Flash** prevents the upload. Once programming starts, let it finish.

A standalone RTL project such as the [UART probe](../ide/latch/README.md#try-the-tang-nano-20k) skips the software compile. Check the confirmation for any previously exported firmware in that design's folder. An RTL example opened in a separate folder cannot embed the software selected in your original folder.

## Export for simulation or manual programming

1. In **Software**, select the executable specified by `fpga.toml` if present, build it with **Build**, then choose **FPGA → Export Firmware for RTL**. If the source changed, rebuild first. Resolve any build errors or file conflicts before exporting.
2. In **RTL**, build the Verilator simulation or run the testbench. Repeat the build and export after software edits. A changed export invalidates the old trace, test results, route and packed image.
3. To program manually, [synthesize and route](../ide/latch/docs/guide.md#hardware), review timing and select **Pack → Lab**. Sign in, reserve the board and confirm **Load SRAM…**. A persistent **Write flash…** operation requires support from the board host and separate confirmation.

## Example memory

This 4 KiB synchronous instruction ROM demonstrates the byte-to-word address conversion. Connect it to an address-decoded region starting at zero. A working OS needs matching writable RAM, stack space, peripherals and reset logic in the CPU design. Size the memory for the firmware and initialize any required space after the image separately.

```verilog
module firmware_rom (
    input  wire        clk,
    input  wire [11:0] byte_address,
    output reg  [31:0] word_out
);
    reg [31:0] mem [0:1023];
    initial $readmemh("firmware.hex", mem);
    always @(posedge clk)
        word_out <= mem[byte_address[11:2]];
endmodule
```

For a quick wiring check, assemble `@asm:byte 1,2,3,4` and export it. With the address held at zero, the first rising edge should produce `32'h04030201`. The byte sequence is test data.

## Generated files

Both workflows write up to 262,144 words (1 MiB binary) in `.ember-firmware/` under the open workspace root. The IDE excludes this directory from Explorer and file sharing. A later export replaces the previous generated set. Move modified files or unrelated content aside first. Keep the root-level name `firmware.hex` free for the tool snapshot.

| File | Contents |
| --- | --- |
| `firmware.bin` | Raw little-endian 32-bit words, matching `emberc --emit bin` |
| `firmware.hex` | One 8, 16 or 32-bit hexadecimal element per line, starting at byte address zero |
| `firmware.json` | Entry, word count, memory and stack configuration, and SHA-256 digests |

Both images preserve holes filled by the assembler. They stop at the end of the load image. The memory sizes in the manifest describe software requirements and do not resize the RTL.

## Send a binary to a UART bootloader

If the running design has a bootloader that accepts this exact raw binary, build the software and choose **FPGA → Send Firmware to UART Bootloader…**. In **Lab**, reserve the board, wait until the bootloader is listening at the configured baud rate, then choose **Send raw…** and confirm. This transfer adds no address, framing or handshake. Verify the bootloader's response in the console.
