# Ember

[Open the IDE](https://apps.clung.us/ember/) · [Desktop app](ide/README.md) · [Language](docs/language.md) · [EmberASM](docs/assembly.md) · [EmberCPU](docs/cpu.md)

Ember is a systems programming language for **EmberCPU**, a simulated 32-bit processor with six general-purpose registers and byte-addressed memory. The Rust compiler translates Ember into **EmberASM**, the processor’s assembly language. You can write, compile and debug programs entirely in your browser.

## Install or update the desktop IDE on Linux

On x86-64 Arch Linux this checks the download and opens the regular `sudo pacman -U` prompt. Fresh Debian and Ubuntu installs use apt. Fedora uses dnf. Other distributions get the per-user tarball.

```sh
curl -fsSL https://github.com/bigclungus/ember/releases/latest/download/install-linux.sh | bash
```

[Review the installer](ide/packaging/linux/install-linux.sh) · [Linux requirements and manual installation](ide/LINUX.md) · [Mac and Windows downloads](https://github.com/bigclungus/ember/releases/latest)

## Quick start

1. In the desktop IDE, use **F1 → Open Starter workspace**. In either IDE, open the starter `main.mbr` and select **Run**. The board displays **Hello, Ember!** and lights GPIO pin 0 when `factorial(5)` returns 120.
2. Select **Live ASM** and click an instruction inside `factorial` to highlight its Ember source.
3. Set a breakpoint inside `factorial` and press **F5**. Step into a recursive call with **F11** and watch the stack grow.

## Write to the display

On the starter board, address `0xE1010` holds the first character cell. This Ember program writes **A** to it.

```ember
fn main() {
  let display = 0xE1010 as *Word
  display[0] = 'A' as Uint as Word
}
```

You can also run a standalone `.asm` file. Here’s the same write in EmberASM.

```asm
mov a, 'A'
mov [0xE1010], a
halt
```

## Explore

- [IDE and debugger](docs/ide.md) · [Boards and devices](docs/hardware.md)
- [Compiler CLI and projects](docs/projects.md) · [Calling between Ember and assembly](docs/interop.md)
- [Standard library](https://github.com/Centronias/ember-std) · [Drivers](https://github.com/Centronias/ember-drivers)
- [Build and test](docs/development.md) · [Compiler architecture](docs/compiler-architecture.md)
