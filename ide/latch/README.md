# Latch in Ember

This is the native RTL workbench in [Ember desktop](../README.md). It integrates [jhead/latch at 1a7b5b4](https://github.com/jhead/latch/tree/1a7b5b4eeb6ccb13ed6d4d2afab9a59c08b4be9d) as a GPUI library. The board package data includes the [Apicula notice](src/device/LICENSE.apicula).

Open a trusted local folder in Ember and choose a `.v` or `.sv` file in Explorer. The toolbar, inspector and bottom panel switch to RTL in the same window. Click an Ember or ASM tab to return to the software debugger. Use **Software** and **RTL** in the title bar or **Ctrl+Tab** to switch at any time. With no local folder attached, **RTL** opens the bundled counter. Press **F1** in RTL for commands and examples.

| Task | Where to work |
| --- | --- |
| Build Ember or ASM, debug an OS and inspect the software CPU | Ember editor, Run and Debug |
| Stage an Ember or ASM image for RTL simulation or manual synthesis | [FPGA → Export Firmware for RTL](../../docs/firmware.md) |
| Drive a simulation top, inspect signals or run a self-checking testbench | RTL, **Waveforms** and **Tests** |
| Map pins, synthesize, route, inspect timing and pack | RTL, **Hardware** |
| Reserve the board, reset it or exchange serial data | RTL, [Lab](../../lab/README.md) |
| Compile firmware and program the reserved Tang Nano 20K | [Build & Flash](../../docs/firmware.md#build--flash) |

The software CPU and Verilator have independent clocks, breakpoints, registers and RAM. **Build & Flash** compiles a fresh load image without replacing the program in the software debugger. Your RTL must load `firmware.hex` and implement the instruction set, address map, RAM and peripherals needed to boot that image. The bundled probe exercises UART on its own.

## Install the tools you need

- **RTL simulation** uses Verilator 5, Make and a C++ compiler. Only simulate trusted code. The generated native executable runs with your permissions.
- **Hardware builds** use Yosys, nextpnr-himbaechel with Gowin support and gowin_pack. Use [OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build/releases) on Linux or see the [macOS setup](docs/guide.md#hardware-tools). The toolchain runs on the computer running Ember. Put executables on its PATH or configure the absolute paths described in the guide. Windows needs native executables for the toolchain, including Make and the generated simulator. The complete FPGA flow was tested on Linux.
- **Board access** uses your browser to sign in to the [shared Lab](../../lab/README.md). Only the board host needs USB access and openFPGALoader. A standalone lab can use a private connection profile outside your workspace.
- The browser and software CPU simulator have no dependency on an HDL toolchain or USB host.

## Try the Tang Nano 20K

1. Select **RTL**, press **F1** and choose **Open Tang Nano 20K UART probe example**. This creates editable copies of [the probe and its testbench](examples/UartProbe/). It sets 6,000 simulation cycles. The first setup selects the Tang board, clock, pins and `uart_probe` hardware top.
2. Run **Tests**. The testbench sends `e` as a serial frame and checks for `E`. The design flips bit 5 of each byte. Select the testbench as the simulation top to inspect its waveform.
3. In **Hardware**, verify the `uart_probe` top, 27 MHz clock and pin map against your board. In **Lab**, select **Sign in** and complete the browser prompt. Choose **Take control** or **Join queue** and wait for your turn.
4. Click **Build & Flash**. Confirm the target and standalone design. Ember synthesizes, routes, checks timing and packs the probe, then replaces the running design in SRAM. Power cycling discards the temporary load.
5. In **Lab**, set the UART line ending to **None** and send `ember` at 115200 baud. Expect `EMBER`. Other connected participants can see the reply. Choose **Release** when done.

To inspect the route before programming, use the [manual hardware workflow](docs/guide.md#hardware) and **Pack → Lab**. In **Lab**, choose **Load SRAM…** and confirm. Packing alone leaves the board unchanged.

[Full editor and hardware guide](docs/guide.md) · [Board profiles](Boards/README.md) · [Firmware format](../../docs/firmware.md) · [Lab setup and access](../../lab/README.md)
