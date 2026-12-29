# EmberCPU

EmberCPU is a 32-bit processor implemented in [Rust](../src/). A through F are general-purpose registers. PC holds the instruction address, SP points to the top of the stack, S holds status flags and CAUSE identifies the active interrupt.

[Memory](#byte-addressing) · [Interrupt handlers](#shared-interrupt-handlers) · [Software interrupts](#software-interrupts) · [Encoding](#embercpu-encoding) · [Instructions](assembly.md#instructions)

## Byte addressing

The default machine has 1 MiB of memory and a 64 KiB stack. Change the emulator layout in the application entry file.

```ember
@!memory(512 KiB)
@!stack(32 KiB)
```

Specify bytes, KiB or MiB. Sizes must be multiples of four. The stack needs at least eight bytes and must leave room for code. Direct addresses use 20 bits, so 1 MiB is the maximum. For a smaller target use `emberc --target-memory 128KiB --target-stack 4KiB --check main.mbr`. These limits also supply the defaults when directives are absent. The compiler checks the static image and individual frames. Recursion and heap exhaustion still depend on execution. Use the same layout when loading a raw binary. JSON and generated assembly preserve the configuration.

The configured stack size reserves space at the top of RAM when laying out the image, devices and heap. At runtime, a scheduler can save SP and load a new SP with MOV. For an empty stack, use the aligned address just past the allocated buffer. Inside an interrupt handler, point SP at the saved S word with the resume PC at SP + 4 before executing IRET.

The CPU checks that stack accesses touch aligned RAM. It has no per-task bounds. A push past the start of a stack can silently overwrite adjacent RAM. Switching SP leaves the heap layout unchanged, so keep each task's stack buffer allocated while it is in use.

One flat address space holds code, data, I/O and stack. All addresses and offsets count bytes. A word occupies four consecutive bytes, least significant byte first. A word access or instruction fetch must start at a multiple of four. Board registers accept word transfers only.

```ember
fn main() {
  let buf = [0 as Byte; 4];
  buf[0] = 0x11;
  buf[1] = 0x22;
  buf[2] = 0x33;
  buf[3] = 0x44;
  let word = *(buf.ptr as *Uint); // 0x44332211
}
```

Use byte transfers for packed text in RAM. On the starter board, `mov a, [0xE0000]` pops one keyboard event and `mov [0xE1010], a` writes one display cell. Use the register reference in **Hardware** for other boards.

## Interrupt entry

The CPU reads vector `n` from byte address `4 + 4 * n`. Each entry is a four-byte handler address. Entry pushes the resume PC and S, clears the interrupt enable bit in S and jumps to the handler. The handler must save any general registers it changes. `IRET` restores S and PC. Interrupts cannot nest. See the [keyboard driver](hardware.md#keyboard-driver) for a complete hardware example.

## Waiting for an interrupt

`WFI` (opcode 43) advances PC once and parks the CPU until a hardware IRQ can be serviced. The IDE shows **Waiting**. Board clocks, timers and inputs keep working, but the CPU retires no instructions while parked. Run continues automatically on an IRQ. Stepping a parked CPU advances the board one cycle.

If an IRQ is already pending at `WFI`, the CPU enters the handler immediately. In both cases `IRET` resumes at the following instruction. Acknowledge the device in the handler to prevent repeated delivery. With interrupts disabled or inside a handler, `WFI` acts like `NOP`. It never changes the interrupt mask. `HALT` still requires a reset.

## Shared interrupt handlers

Multiple vector entries can point to the same function. Read `CAUSE` to tell which one fired. Bits 0 through 7 hold the vector number and bits 8 through 9 identify the source.

| Context | CAUSE |
| --- | --- |
| Ordinary execution | `0` |
| Board IRQ n | `0x100 + n` |
| Software INT n | `0x200 + n` |

For example, IRQ 1 produces `0x101` and `int 1` produces `0x201`. Both use the handler address at byte 8. This wrapper passes the full value in A to an ordinary Ember function named `dispatch(reason: Uint)`.

```ember
asm fn entry() {
  @asm:push a, b, c, d, e, f
  mov a, cause
  call dispatch
  @asm:pop f, e, d, c, b, a
  iret
}
```

Inside `dispatch`, check `reason >> 8` before using `reason & 255` as a vector index. A successful interrupt entry sets CAUSE. It stays constant across calls, even after the device is acknowledged. IRET and reset clear it. Interrupts still save only PC and S on the stack. CPU faults still stop execution.

## Software interrupts

EmberASM reserves no table automatically. Put a jump at address zero, followed by vector words in order. Fill unused slots with zero. The CPU reads the word on every INT, so the table is writable like any other memory. It cannot distinguish a missing slot from program data that happens to be a valid address.

```asm
jmp start
@asm:data increment
start:
  mov a, 41
  int 0
  halt
increment:
  add a, 1
  iret
```

A returns with 42. IRET restores the saved flags and resumes at HALT. Handlers choose which general registers to preserve. There is no privilege transition or built-in syscall ABI. The Ember board build reserves the table. Bare EmberASM images supply their own entries.

## EmberCPU encoding

Each instruction occupies one 32-bit word. The low byte selects the opcode.
Register IDs 0 through 9 denote A, B, C, S, PC, SP, D, E, F and CAUSE in that order. Instructions that would write CAUSE are invalid.
Unused bits must be zero.

| Form | Bits 8 to 11 | Bits 12 to 15 | Bits 16 to 31 |
| --- | --- | --- | --- |
| Two registers | First | Second | Zero |
| Direct read or write | Data register | Low 4 bits of address | High 16 bits of address |
| Register-relative read or write | First register | Second register | Signed two’s complement offset |
| Immediate | Destination | Low 4 bits of immediate | High 16 bits of immediate |
| PUSH or POP | Register | Zero | Zero |

MOV uses opcodes 2 and 3 for immediate and register copies, 6 and 7 for
register-relative reads and writes, and 36 and 37 for direct reads and writes.
Byte transfers use 38 and 39 for register-relative reads and writes, and 40 and 41 for direct reads and writes.
Direct operands resolve to 20-bit byte addresses at assembly time. Other binary
operations set opcode bit 7 for an immediate. Branches and CALL store their
20-bit absolute byte target starting at bit 8. See [instructions.rs](../src/instructions.rs)
for the opcode mapping. Reassemble programs written for earlier encodings.
