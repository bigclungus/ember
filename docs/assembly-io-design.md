# EmberASM and I/O implementation notes

See the [EmberASM reference](../README.md#instructions) for current syntax and device behavior.

The browser assembler strips comments and expands case-insensitive `%name` references outside quoted literals. It lays out strings and multi-register directives before resolving forward references, so a label after a list of pushes points past the entire list. Address placement must be known during layout. I/O declarations precede labels, instructions and configuration, but can follow preprocessor definitions. Device aliases may use forward references. Cycles, duplicate mappings and collisions with emitted words are errors.

The assembler selects each single-word opcode from the operands. The WASM encoder and inspector validate words with the execution decoder. Arithmetic on labels is evaluated by the assembler. A bracketed register such as `[SP + 1]` adds a signed word offset at execution time. A bracketed expression such as `[buffer + 1]` or `[100]` encodes the absolute address in the instruction. Both forms use the same memory and device access rules.

The core Rust `Memory` routes reads and writes to mapped devices. EmberCPU instructions and instruction fetch use this path, while the browser inspector uses a separate device state accessor. The browser loads the zero-filled program first and then maps declared devices, so gaps may contain devices without being treated as explicit code or data. Load / reset creates a fresh session and zero-initialized devices.
