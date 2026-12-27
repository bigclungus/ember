# Ember compiler architecture

The native compiler and the browser use the same Rust crates. The native tools build with stable Rust and Cargo alone.

## Boundaries

- **EmberCPU** owns the instruction set, encoding and decoding, memory, devices and execution. It has no dependency on compilers, files, a web session or the DOM.
- **EmberASM** is a Rust library using EmberCPU. It owns assembly preprocessing, symbol resolution, operand checking, instruction assembly, disassembly and source line mappings.
- **The Ember compiler** is a Rust library using EmberASM. It owns include resolution, lexing, parsing, name resolution, type checking, layout, monomorphization, lowering, runtime routines, inline assembly validation, code generation and debug information.
- **emberc** is a native frontend. It reads the entry file and supplies project files to the library. It formats diagnostics for a terminal and writes the requested output. For example, the command `emberc ~/dev/main.ember` works independently of the web app.
- **The WASM adapter** exposes the same libraries. It handles data transfer and browser session state. TypeScript handles browser storage, editor interaction, rendering, device widgets and invoking the adapter. Language rules belong in Rust, including those needed by the inspector.

## Shared contract

The compiler accepts the text of the virtual `/main` entry and a source provider. A browser supplies a virtual project, while a CLI supplies files from a project directory. Include paths like `/lib/math` stay project-relative on both hosts. The library owns inclusion order, cycle detection, limits and source attribution. File directives are legal only at top-level declaration boundaries. The compiler checks placement before reading or skipping an include. A path on the active stack reports a cycle. A completed path is skipped without another read or expansion. The include set belongs to one build.

The Rust resolver expands repository aliases into keys of the form `https://github.com/owner/repo.git#/path`. A missing external key is returned in `Build.missing` so the host can supply a source and retry. The IDE and native driver supply the adjacent `ember.toml` to the Rust resolver. They fetch public GitHub objects on demand and pin used revisions in `ember.lock`. Local aliases preserve their physical source paths. The browser simulator sends MMIO transactions to the worker through the WASM bus. The IDE turns template choices into TypeScript files before starting that worker.

`compile_value` parses a separate expression token stream with the project's types in scope. It generates a private entry function whose result binding records the frame offset, type and first live PC. The Value panel instantiates a separate WebAssembly CPU and pauses there to inspect the result before frame teardown.

A build retains the completed stages, even when a later stage fails. Expose tokens, AST, type and binding information, specialized functions, assembly, program words, symbols, source mappings and diagnostics. Use stable IDs for relationships between objects. Preserve original file locations and distinguish specializations. Spans use half-open UTF-16 offsets and one-based lines and columns on both hosts. Each expanded line has an origin when includes are present.

## Implementation and verification

The Cargo workspace contains `ember-cpu` at the root, `ember-asm` in `asm/`, `ember-compiler` and its `emberc` binary in `compiler/`, and the WASM adapter in `web/`. The adapter keeps its existing CPU session and exposes synchronous toolchain requests in `web/src/toolchain.rs`. The browser transfers UTF-8 through WASM-owned buffers, refreshing views after calls that might grow memory. It rebuilds references from stable IDs for inspector rendering. The CLI's `--emit json` and WASM serialize the same build structure.

Run `cargo test --locked --workspace` for native tests, including assembly round trips, multi-file CLI output, diagnostics and generated code running on EmberCPU. Run `pnpm test` with the browser toolchain installed for the UI suite. Its parity test compares the full native and WASM build representations and checks the location and message of an error in an included file.
