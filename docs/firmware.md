# Build an FPGA firmware image

Open a local folder containing both the software and RTL. For example, keep `os/main.mbr` or `boot.asm` alongside `rtl/memory.v` and `sim/tb.sv`. Choose **Verilog & SystemVerilog · Latch RTL workbench** to open that same folder for HDL. The firmware image is available even to design files in subfolders.

1. Select the Ember entry point, or activate the assembly tab. **Build** it and debug on the software CPU as needed.
2. Run **Export FPGA firmware for RTL · ROM** from the command palette. The IDE uses the compiled load image, including unsaved changes in that build. Execution and debugger memory writes leave the export unchanged. A pending build, changed source, build error, conflicting local edits or a library without an executable image blocks export.
3. Use `$readmemh("firmware.hex", mem)` in your RTL. Build the Verilator model or run the testbench. The IDE stages a private copy of the image for each tool. Re-export after changing software. The open workbench invalidates the previous trace, test results, route and packed image.
4. Select the hardware top and board, verify the pin constraints and clock, then run synthesis and place and route. Pack a fresh bitstream, reserve the board, program it and watch the UART console. Changing an embedded image requires rebuilding the hardware.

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

The output lives in `.ember-firmware/` under the open workspace root. The IDE keeps this directory outside the source tree and file sharing. A later export replaces the previous generated set. Move modified files or unrelated content aside first. Keep the root-level name `firmware.hex` free for the tool snapshot.

| File | Contents |
| --- | --- |
| `firmware.bin` | Raw little-endian 32-bit words, matching `emberc --emit bin` |
| `firmware.hex` | One eight-digit hexadecimal word per line, starting at byte address zero |
| `firmware.json` | Entry, word count, memory and stack configuration, and SHA-256 digests |

Both images preserve holes filled by the assembler. They stop at the end of the load image. The memory sizes in the manifest describe software requirements and do not resize the RTL.

If the running design already has a bootloader that accepts this exact raw binary over UART, choose **Send firmware to UART bootloader…**, reserve the board and confirm the transfer. The board must be ready to receive it at the configured baud rate. This transfer adds no address, framing or handshake. Verify the bootloader's response in the console.
