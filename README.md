# Ember

[Open Ember](https://apps.clung.us/ember/) to write a program, inspect its compilation to EmberASM, and step through it on EmberCPU. The 32-bit processor is written in Rust and has six general-purpose registers, a status register, a program counter, a stack pointer and unified word-addressed memory.

## EmberASM example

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

## Ember source workspace

**Code** compiles a single Ember source file as you type. Inspect tokens, an expandable AST, types and frame allocations, EmberASM, or encoded words. Click an output row to select the corresponding source. Hover to highlight a span. Use **Debug** to stop before the first instruction or **Run** to execute. **Edit as EmberASM** copies the generated listing into the independent EmberASM draft after confirming replacement.

```ember
io key: textin = textin(on_key);
io display: textout = textout(32);
io button: switch = switch(_);
io light: lamp;

fn on_key() {
    *display = *key;
}

fn main() {
    loop { *light = *button; }
}
```

- Declare IO first. Allocation proceeds down from 31744 in word units. A display reserves its width. Inputs require a handler name or `_` for polling. Handlers take no arguments and return unit. The compiler generates interrupt entry code and preserves registers. Reading text input consumes a character. This example echoes printable characters. A newline faults on the display.
- Define `fn main() -> ()`. Omitting the return type means unit. Use `uint`, `*uint` and further pointer levels. Variables are mutable and may infer their type. A final expression without a semicolon supplies the value of a block. Explicit `return value;`, `if` and `else`, `while`, `loop`, `break;` and `continue;` are supported.
- Arithmetic wraps at 32 bits. Use decimal, hexadecimal or binary integers. Comparisons and logical operations yield 0 or 1. Nonzero is true. `&&` and `||` short circuit. Use `&x` for a local’s address, `*p` for dereferencing, and `1000 as *uint` for a raw address. Pointers are unchecked. Keep local addresses within their lifetimes. Direct IO access is checked statically and indirect access can fault at runtime.
- Arguments evaluate left to right. The first three travel in A, B and C. The fourth starts at [F + 2]. The caller removes stack arguments. Results use A. D, E and F are preserved. [F] stores the caller’s F and [F + 1] holds the return PC. Register arguments spill to fixed frame slots followed by locals at negative offsets. Generated names use `fn_` for functions. Global declarations must have unique names ignoring case.

**Debugger** holds a snapshot independent of subsequent edits. Click an executable listing row to toggle a breakpoint at its first instruction. **Step** executes an instruction. **Step line** runs until the source line changes, a breakpoint or stop occurs, or the CPU has executed 10,000 instructions. In a compiled run, **Locals** walks active frames using F. Hover underlined variable references to see live values. During frame setup or teardown and at interrupt boundaries a complete call chain may be unavailable.

The two drafts and pane split persist locally. Ember reads previous drafts, slots and display preferences on the same browser and origin. Symbols, source mappings and breakpoints live in the current session. Editing a transferred listing removes its source mapping for future runs. Loading that listing as plain assembly still supports instruction stepping, labels and memory inspection.

### Planned work

- Explore multiple source files, followed by shared program and library storage with uploads restricted to authorized GitHub identities.
- Prototype a language server and execution outside the browser. The compiler takes source text and a CPU encoder without DOM dependencies.
- See the [builtin type proposal](docs/builtin-types.md) for booleans, ASCII characters and signed integers. Structs and associated functions come later.

## Instructions

| Mnemonic | Syntax | Effect |
| --- | --- | --- |
| `NOP` | `NOP` | Advance PC without changing registers or memory. |
| `HALT` | `HALT` | Stop until reset; PC stays on HALT, and interrupts cannot wake the CPU. |
| `MOV` | `MOV reg, src` | Copy a register or a 20-bit immediate into a register. |
| `MOV` | `MOV reg, [addr]` | Read a word at an absolute address. `MOV A, [item]` reads the value stored at item. `MOV A, item` copies its address. |
| `MOV` | `MOV [addr], reg` | Write a register to an absolute address. Examples include `MOV [item + 1], A` and `MOV [100], B`. |
| `MOV` | `MOV reg, [base + offset]` | Read a word from memory into a register. Example `MOV A, [SP + 3]`. |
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
| `CALL` | `CALL addr` | Push the next PC and jump to addr. |
| `RET` | `RET` | Pop PC and jump directly; an out-of-memory address faults without popping. |
| `ENABLEINT` / `DISABLEINT` | `ENABLEINT` / `DISABLEINT` | Set or clear S bit 2, enabling or disabling interrupts. |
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
| `@pp:define` | `@pp:define name, text` | Replace `%name` outside quotes with the text following the first comma. Bare names stay unchanged. Definitions can precede I/O and nest. Define all dependencies before use. Duplicate names, missing names and cycles are errors. |
| `@conf:stack` | `@conf:stack` | Enable the downward-growing stack at 31744 through 32767. Use once after I/O declarations and before code, labels or assembly directives. |
| `@asm:push` | `@asm:push reg, ...` | Emit a PUSH for each register from left to right. Requires at least one register. |
| `@asm:pop` | `@asm:pop reg, ...` | Emit a POP for each register from left to right. To undo `@asm:push A, B`, use `@asm:pop B, A`. Each instruction steps separately. |
| `@asm:address` | `@asm:address expr` or `#expr` | Set the next word address (0 to 32767). Use numbers and already resolvable labels. Cannot move backwards. Gaps are zero-filled. Emits no words. |
| `@asm:data` | `@asm:data value, ...` | Emit one or more sequential words from numbers, labels, ASCII characters or strings. A string emits one word per character, without a terminator. `WORD` is not supported. |
| `@io:lamp` | `@io:lamp name, device_addr` | Declare a named write-only lamp. Writing 0 turns it off; any other value turns it on. Reading it faults without advancing PC. |
| `@io:switch` | `@io:switch name, device_addr[, handler]` | Read-only switch, 0 or 1; changes latch an interrupt if a handler is specified. Writes fault. |
| `@io:textout` | `@io:textout name, device_addr, width` | Write-only fixed display of `width` cells at consecutive addresses. Store printable ASCII (32 to 126) to replace a cell, or 0 to clear it. Other values and reads fault. |
| `@io:textin` | `@io:textin name, device_addr[, handler]` | Read-only single-character input. Send one printable ASCII character, or empty for newline. New input is dropped while occupied. Reading consumes it or returns 0 when empty, writes fault. Interrupt pending while unread if a handler is specified. |

## Term definitions

| Term | Meaning |
| --- | --- |
| Statement | One instruction, directive, or comment per line. Outside quotes, `;` starts a comment. Directives start with `@`, except the `#` address shorthand. Operands are comma-separated; mnemonics and register names are case insensitive. |
| `reg` | `A`, `B`, `C`, `D`, `E`, `F`, `S`, `PC` or `SP`. All are readable and writable. |
| `number` | Unsigned decimal, `0x` hexadecimal, or `0b` binary. Prefixes and hex digits are case insensitive. |
| `expr` | Chain numbers, labels and ASCII character literals with `+` or `-` from left to right. For example, `end - start + 1`. The assembler checks the final result against its field size. |
| `src` | Register or unsigned 20-bit immediate expression (0 to 1,048,575). Each instruction occupies one word. Larger constants can be stored with `@asm:data` and read from memory. |
| `[base + offset]` | One register plus an optional signed 16-bit offset in words (-32768 through 32767). Examples include `[A]`, `[SP - 2]` and `[B + %size]`. The CPU adds the offset at runtime and faults if the address falls outside memory. |
| `addr` | An expression resolving to a word address from 0 to 32767. |
| `word32` | Raw unsigned word from 0 to 4,294,967,295. |
| `value` | An expression fitting a `word32`, or a string for `@asm:data`. |
| Label / `name` | Case-insensitive identifier matching `[a-zA-Z_][a-zA-Z0-9_]*`. Define `loop:` on its own or before a statement; it marks the current address, even before an address directive. Device names share this namespace. Register names are reserved. Jumps, immediate operands, data and device addresses accept forward or backward labels. Duplicate or unknown labels are errors. |
| Literals | Character literals like `'a'` contain exactly one ASCII character; strings like `"a, b; c"` are allowed only in `@asm:data`. `\0` and `\n` represent ASCII 0 and 10. Other backslashes are literal; quotes cannot be escaped and protect commas and semicolons. Empty and non-ASCII literals are errors. |
| `device_addr` | Address expression using numbers and labels, from 0 to 32767. Device declarations precede code and assembler directives. Device ranges cannot overlap each other, explicit code, data or stack; zero-filled gaps are allowed. Reset clears device state. Fetches obey device read rules; failed instructions do not consume input. |
| Interrupts | Optional `handler` is an integer address or forward/backward label in loaded memory, not a device; requires `@conf:stack`. Lowest device address wins. Switch changes coalesce; input is pending while unread. Before fetch, enabled entry atomically pushes PC then S, clears S bit 2 and jumps to handler. No nesting even if re-enabled. Entry counts as one Step; handler saves other registers. `IRET` restores S then PC. Stack faults leave state unchanged. Finished programs and faults do not restart automatically. |
| Program slots | The working draft is saved in browser local storage; four numbered slots can be explicitly saved and opened. Storage is local to this browser and can be cleared. |
| SP / stack | SP starts at 32768 with a stack, otherwise 0. Stack operations require the directive and validate SP between 31744 and 32768: push at 31744 overflows, pop at 32768 underflows. Faults leave state unchanged. They preserve flags except POP S. Ordinary memory operations can overwrite stack words. Devices, explicit code and data cannot occupy the reserved range. |
| Memory / PC | 32,768 32-bit word addresses shared by program and data; stores can overwrite code. Ordinary instructions write their result then advance PC by one, including when writing PC. Jumps, CALL and RET set PC directly. Invalid memory access or instruction encoding stops without advancing PC. Zero is not a valid instruction. |
| Load / Step / Run | Load resets the CPU and loads the program; editing requires loading again. Step executes one instruction. Run stops on HALT, an error or when PC reaches or passes the end of the loaded program. HALT requires Load / reset before running again. |
| Arithmetic / S bit 1 | ADD, SUB and MUL write the low 32 bits and continue. A wrap sets S bit 1 for JO. Otherwise they clear it, as does successful DIV. This flag update also applies when S is the destination. Division by zero faults without changing state. |

## Debugger

Load a program and open **Debugger** beside **EmberASM** to see the registers and flags while stepping or running.

- **Memory** shows decimal row addresses. Add the column offset to get the word address. Enter a decimal address, label or device name to jump there. **Follow PC** tracks the next instruction.
- **Stack** shows the reserved words from 31744 to 32767 when `@conf:stack` is enabled. The stack grows downward. **Follow SP** tracks the top occupied word. An empty stack has SP 32768.
- Choose **DEC**, **HEX**, **ASCII** or **ASM** for the grid. Select a word to inspect all four formats together. Arrow keys move the selection within the grid. Selecting a word or jumping to an address turns off following.
- Writes flash even when the value stays the same. Inspecting a text input leaves the character available to the program.
- Each view remembers its own **Rows** setting in this browser. **Auto** fits the available height.

## EmberCPU encoding

Each instruction occupies one 32-bit word. The low byte selects the opcode.
Register IDs 0 through 8 denote A, B, C, S, PC, SP, D, E and F in that order.
Unused bits must be zero.

| Form | Bits 8 to 11 | Bits 12 to 15 | Bits 16 to 31 |
| --- | --- | --- | --- |
| Two registers | First | Second | Zero |
| Direct read or write | Data register | Low 4 bits of address | High 11 bits of address, then 5 zero bits |
| Register-relative read or write | First register | Second register | Signed two’s complement offset |
| Immediate | Destination | Low 4 bits of immediate | High 16 bits of immediate |
| PUSH or POP | Register | Zero | Zero |

MOV uses opcodes 2 and 3 for immediate and register copies, 6 and 7 for
register-relative reads and writes, and 36 and 37 for direct reads and writes.
Direct operands resolve to 15-bit word addresses at assembly time. Other binary
operations set opcode bit 7 for an immediate. Branches and CALL store their
15-bit absolute word target starting at bit 8. See [instructions.rs](src/instructions.rs)
for the opcode mapping. Reassemble programs written for earlier encodings.

## Building the browser app

Use Node.js 24, pnpm 11, Bash and stable Rust with Cargo on your PATH.
From the repository root, run

```sh
rustup target add wasm32-unknown-unknown
pnpm install --frozen-lockfile
pnpm typecheck
pnpm build
```

The build compiles the TypeScript modules, tests and HTTP server into
`build/`, builds the Rust WebAssembly module and stages the runtime files
in `dist/`. Serve `dist/` over HTTP to try the page locally, for example
with `python3 -m http.server --directory dist 8000`. Rebuild after edits.

Run both Rust test suites and the browser logic tests with

```sh
cargo test --locked
cargo test --locked --manifest-path web/Cargo.toml
pnpm test
```

`pnpm test` rebuilds first and runs the compiled tests in Node against
the same modules and WASM used by the page. On the Clungus host, publish
a successful build with `clungus-app publish ember dist`.

The Rust crates are `ember-cpu` and `ember-cpu-web`. The latter builds `ember_cpu_web.wasm`. The old address uses a separate redirect in `deploy/legacy`, published with `clungus-app publish toy-cpu deploy/legacy` after verifying Ember. Ordinary releases only need to publish `ember`.
