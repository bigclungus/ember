# EmberASM reference

[Operands](#term-definitions) · [Instructions](#instructions) · [Directives](#directives) · [Encoding](cpu.md#embercpu-encoding) · [Embedded assembly](interop.md)

Open a standalone `.asm` file in the [IDE](ide.md) and choose **Run**. This example leaves 15 in register B and at byte address 100. Open **Memory** to inspect the result.

```asm
; Sum 5 + 4 + 3 + 2 + 1 at address 100
@pp:define count, 5
mov a, %count
mov b, 0
loop:
  add b, a
  sub a, 1
  cmp a, 0
  jgt loop
mov [100], b
halt
```

Use two spaces per indentation level in EmberASM. Whitespace before an instruction is optional.

## Term definitions

| Term | Meaning |
| --- | --- |
| Statement | One instruction, directive, or comment per line. Outside quotes, `;` starts a comment. Directives start with `@`, except the `#` address shorthand. Operands are comma-separated; mnemonics and register names are case insensitive. |
| `reg` | `A`, `B`, `C`, `D`, `E`, `F`, `S`, `PC` and `SP` are readable and writable. `CAUSE` is read-only. |
| `number` | Unsigned decimal, `0x` hexadecimal, or `0b` binary. Prefixes and hex digits are case insensitive. |
| `expr` | Chain numbers, labels and ASCII character literals with `+` or `-` from left to right. For example, `end - start + 1`. The assembler checks the final result against its field size. |
| `src` | Register or unsigned 20-bit immediate expression (0 to 1,048,575). Each instruction occupies one word. Larger constants can be stored with `@asm:data` and read from memory. |
| `[base + offset]` | One register plus an optional signed 16-bit offset in bytes (-32768 through 32767). Examples include `[A]`, `[SP - 8]` and `[B + %size]`. The CPU adds the offset at runtime and faults if the address falls outside memory. |
| `addr` | An expression resolving to a byte address from 0 to 1048575. |
| `word32` | Raw unsigned word from 0 to 4,294,967,295. |
| `value` | An expression fitting a `word32`, or a string for `@asm:data` or `@asm:byte`. |
| Label / `name` | Case-insensitive identifier matching `[a-zA-Z_][a-zA-Z0-9_]*`. Define `loop:` on its own or before a statement; it marks the current address, even before an address directive. Register names are reserved. Jumps, immediate operands, and data accept forward or backward labels. Duplicate or unknown labels are errors. |
| Literals | Character literals like `'a'` contain exactly one ASCII character; strings like `"a, b; c"` are allowed only in `@asm:data` or `@asm:byte`. `\0` and `\n` represent ASCII 0 and 10. Other backslashes are literal; quotes cannot be escaped and protect commas and semicolons. Empty and non-ASCII literals are errors. |
| Interrupts | For hardware interrupts, configure a board and store the handler address at byte 4 + 4 × n. The lowest pending IRQ wins. Enabled entry atomically pushes the resume address then S, clears S bit 2 and jumps to the handler. A pending IRQ at WFI saves PC + 4. No nesting even if re-enabled. Entry takes one CPU cycle. The handler saves other registers. `IRET` restores S then PC. Stack faults leave state unchanged. Finished programs and faults do not restart automatically. |
| SP / stack | PUSH subtracts four and POP adds four. The stack is enabled by default and grows downward. SP starts at the memory size (1048576 by default). With the default layout a push at 983040 overflows and a pop at 1048576 underflows. Faults leave state unchanged. They preserve flags except POP S. Ordinary memory operations can overwrite stack words. Devices, explicit code and data cannot occupy the reserved range. |
| Memory / PC | 1,048,576 bytes by default, shared by program and data. Stores can overwrite code. Instruction fetches and 32-bit transfers require addresses divisible by four. Words are little-endian. Ordinary instructions write their result then advance PC by four, including when writing PC. Jumps, CALL and RET set PC directly. Invalid memory access or instruction encoding stops without advancing PC. Zero is not a valid instruction. |
| Arithmetic / S bit 1 | ADD, SUB and MUL write the low 32 bits and continue. A wrap sets S bit 1 for JO. Otherwise they clear it, as does successful DIV. This flag update also applies when S is the destination. Division by zero faults without changing state. |

## Instructions

| Mnemonic | Syntax | Effect |
| --- | --- | --- |
| `NOP` | `NOP` | Advance PC without changing registers or memory. |
| `WFI` | `WFI` | Wait for a hardware interrupt. Device clocks keep running. `IRET` resumes after `WFI`. With interrupts disabled or inside a handler, advance like `NOP`. |
| `HALT` | `HALT` | Stop until reset; PC stays on HALT, and interrupts cannot wake the CPU. |
| `MOV` | `MOV reg, src` | Copy a register or a 20-bit immediate into a register. |
| `MOV` | `MOV A, byte [buffer]` or `MOV byte [B + 1], A` | Read a byte with zero extension or write the low eight bits. Works with direct and register-relative addresses. Use word transfers for device registers. |
| `MOV` | `MOV reg, [addr]` | Read a word at an absolute address. `MOV A, [item]` reads the value stored at item. `MOV A, item` copies its address. |
| `MOV` | `MOV [addr], reg` | Write a register to an absolute address. Examples include `MOV [item + 4], A` and `MOV [100], B`. |
| `MOV` | `MOV reg, [base + offset]` | Read a word from memory into a register. Example `MOV A, [SP + 12]`. |
| `MOV` | `MOV [base + offset], reg` | Write a register to memory. Example `MOV [B], A`. |
| `ADD` | `ADD reg, src` | Add to the first register, wrapping at 32 bits. |
| `SUB` | `SUB reg, src` | Subtract from the first register, wrapping at 32 bits. |
| `MUL` | `MUL reg, src` | Multiply the first register by the second operand, keeping the low 32 bits. |
| `DIV` | `DIV reg, src` | Unsigned integer division into the first register, discarding the remainder; division by zero faults without changing state. |
| `SHL` | `SHL reg, src` | Logical left shift of the first register by the second; discarded bits are lost, counts of 32 or more yield 0. |
| `SHR` | `SHR reg, src` | Logical right shift of the first register by the second, filling with zeros; counts of 32 or more yield 0. |
| `ROL` | `ROL reg, src` | Rotate the first register left by the second modulo 32. |
| `ROR` | `ROR reg, src` | Rotate the first register right by the second modulo 32. |
| `AND` | `AND reg, src` | Bitwise AND the two operands, storing the result in the first. |
| `OR` | `OR reg, src` | Bitwise OR the two operands, storing the result in the first. |
| `XOR` | `XOR reg, src` | Bitwise XOR the two operands, storing the result in the first. |
| `CMP` | `CMP reg, src` | Compare unsigned values. Set S bit 0 for equality and bit 3 for less than. Clear each when false and preserve other bits. |
| `PUSH` | `PUSH reg` | Push the starting register value; `PUSH SP` pushes the old SP. |
| `POP` | `POP reg` | Pop into the register; for `POP SP`, the popped value replaces the incremented SP. |
| `CALL` | `CALL addr` | Push the next PC and jump to addr. In a raw `asm fn`, [call an impl function](interop.md#calling-an-impl-function-from-emberasm) with `call Foo::bar`. |
| `RET` | `RET` | Pop PC and jump directly; an out-of-memory address faults without popping. |
| `ENABLEINT` / `DISABLEINT` | `ENABLEINT` / `DISABLEINT` | Set or clear S bit 2, enabling or disabling interrupts. |
| `INT` | `INT n` | Invoke vector n (0 to 255) even if device interrupts are disabled. The word at 4 + 4 × n holds the handler address. Saves PC + 4 and S on the stack. A missing, zero or invalid target or nested INT faults. |
| `IRET` | `IRET` | Restore S and PC from the interrupt stack frame and leave the handler; faults outside a handler or on invalid frame. |
| `JMP` | `JMP addr` | Jump unconditionally. |
| `JE` | `JE addr` | Jump if S bit 0 is set. |
| `JNE` | `JNE addr` | Jump if S bit 0 is clear. |
| `JLT` | `JLT addr` | Jump if less than (S bit 3 set). |
| `JGT` | `JGT addr` | Jump if greater than (S bits 0 and 3 clear). |
| `JLE` | `JLE addr` | Jump if less than or equal (S bit 0 or 3 set). |
| `JGE` | `JGE addr` | Jump if greater than or equal (S bit 3 clear). |
| `JO` | `JO addr` | Jump if S bit 1 (overflow/underflow) is set. |

## Directives

| Directive | Syntax | Effect |
| --- | --- | --- |
| `@pp:define` | `@pp:define name, text` | Replace `%name` outside quotes with the text following the first comma. Bare names stay unchanged. Definitions can nest. Define all dependencies before use. Duplicate names, missing names and cycles are errors. |
| `@conf:memory` | `@conf:memory bytes, stackBytes` | Set memory and stack sizes in bytes before code. Both are multiples of four, up to 1 MiB total. The stack is enabled by default. |
| `@conf:noStack` | `@conf:noStack` | Disable the stack and make its bytes available for code or data. Use once before code, labels or data. SP starts at 0. Stack instructions, INT and board IRQ entry fault. |
| `@asm:push` | `@asm:push reg, ...` | Emit a PUSH for each register from left to right. Requires at least one register. |
| `@asm:pop` | `@asm:pop reg, ...` | Emit a POP for each register from left to right. To undo `@asm:push A, B`, use `@asm:pop B, A`. Each instruction steps separately. |
| `@asm:address` | `@asm:address expr` or `#expr` | Set the next byte address (0 to 1048575). Use numbers and already resolvable labels. Cannot move backwards. Gaps are zero-filled. Emits no words. |
| `@asm:byte` | `@asm:byte "hi", 0, 0` | Emit packed bytes from values 0 through 255 or ASCII strings. Add padding before a word or instruction to align it to four bytes. |
| `@asm:data` | `@asm:data value, ...` | Emit one or more sequential words from numbers, labels, ASCII characters or strings. A string emits one word per character, without a terminator. `WORD` is not supported. |
