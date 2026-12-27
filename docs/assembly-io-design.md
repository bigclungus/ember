# EmberASM and I/O implementation notes

See the [EmberASM reference](assembly.md#instructions) and [board guide](hardware.md) for current syntax and device behavior.

The Rust assembler expands case-insensitive `%name` references outside quoted literals. It lays out strings and multi-register directives before resolving forward references. A label after a list of pushes points past the entire list.

Hardware belongs to the board. Set addresses and interrupts in **Hardware**. A program reads and writes aligned words using ordinary MOV instructions. For example, `mov a, [0xE0000]` pops an event from the starter keyboard. `mov [0xE1010], a` writes a formatted word to the first display cell. The key code needs translation to ASCII first.

The CPU routes accesses in the board window to its registers. Debugger peeks have no side effects. Byte transfers are for RAM and fault on device registers. Addresses and offsets count bytes. The assembler packs `@asm:byte` data little-endian and requires explicit padding before the next word or instruction.
