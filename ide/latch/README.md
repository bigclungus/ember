# Latch in Ember

This is the native RTL workbench in [Ember desktop](../README.md). It integrates [jhead/latch at 1a7b5b4](https://github.com/jhead/latch/tree/1a7b5b4eeb6ccb13ed6d4d2afab9a59c08b4be9d) as a GPUI library. The board package data includes the [Apicula notice](src/device/LICENSE.apicula).

Open a trusted local project in Ember. Use the chip in the activity bar, **FPGA → RTL Workbench**, or search for **RTL** in the command palette. A separate window opens for the same folder. Opening the workbench again brings that folder's window forward. With no local folder attached you can try the bundled counter or open a folder directly in Latch. Use **F1** inside the workbench for commands.

| Task | Where to work |
| --- | --- |
| Build Ember or ASM, debug an OS and inspect the software CPU | Ember editor, Run and Debug |
| Hand off the assembled binary and word image | [FPGA → Export Firmware for RTL](../../docs/firmware.md) |
| Drive a hardware top, inspect waveforms or run a self-checking testbench | Latch, **Waveforms** and **Tests** |
| Map actual pins, synthesize, route, inspect timing and pack | Latch, **Hardware** |
| Reserve the device, program, reset or exchange serial data | [Board Lab and UART](../../lab/README.md) |

Software stepping and RTL stepping have independent clocks, breakpoints and run controls. There is no automatic synchronization of CPU registers or live RAM. Firmware export gives each RTL build a reproducible input. Rebuild and export after software changes. A processor design must implement the appropriate instruction set, address map, RAM and peripherals to boot the image. The bundled probe only checks the UART path.

## Install the tools you need

- **RTL simulation** uses Verilator 5, Make and a C++ compiler. Only simulate trusted code. The generated native executable runs with your permissions.
- **Hardware builds** use Yosys, nextpnr-himbaechel with Gowin support and gowin_pack. Use [OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build/releases) on Linux or see the [macOS setup](docs/guide.md#hardware-tools). The toolchain runs on the computer running Ember. Put executables on its PATH or configure the absolute paths described in the guide. Windows needs native executables for the toolchain, including Make and the generated simulator. The complete FPGA flow was tested on Linux.
- **Board access** uses a [private Linux USB host](../../lab/README.md) running openFPGALoader and the included Python service. Only that host needs a USB connection. Each person uses their own profile. The service starts with persistent writes disabled. Keep profiles outside workspaces.
- The browser and software CPU simulator have no dependency on an HDL toolchain or USB host.

## Try the Tang Nano 20K

1. Press **F1** in Latch, then select **Open Tang Nano 20K UART probe example**. This creates editable copies of [the probe and its testbench](examples/UartProbe/). It sets 6,000 simulation cycles. The first setup selects the Tang board, clock, pins and `uart_probe` hardware top.
2. Run **Tests**. The testbench sends `e` as a serial frame and checks for `E`. The design flips bit 5 of each byte. Select the testbench as the simulation top to inspect its waveform.
3. In **Hardware**, review the pin map against your particular board. Run **Synthesize and route**. Check the report and choose **Pack → Lab** to prepare the bitstream. Packing alone never programs a board.
4. Connect using **Use local profile**, then **Take control** or **Join queue**. Confirm the design and choose **Load SRAM…** for a volatile test. Select no line ending and send `ember` at 115200 baud. Expect `EMBER`. Other connected participants can see the reply. Release control when done.
5. For an actual CPU, open its folder, export the software image, connect it using `$readmemh` and repeat verification and the hardware build. **Send Firmware to UART Bootloader** is available for designs with a compatible receiver. It sends raw bytes and requires explicit confirmation.

[Full editor and hardware guide](docs/guide.md) · [Board profiles](Boards/README.md) · [Firmware format](../../docs/firmware.md) · [Lab setup and access](../../lab/README.md)
