# Ember compiler architecture

The target is a single Rust implementation shared by native tools and the browser. A checkout with Rust and Cargo must be able to build the compiler and compile an Ember project with no Node.js, TypeScript, browser, or WebAssembly runtime installed.

## Boundaries

- **EmberCPU** owns the instruction set, encoding and decoding, memory, devices and execution. It has no dependency on compilers, files, a web session or the DOM.
- **EmberASM** is a Rust library using EmberCPU. It owns assembly preprocessing, symbol resolution, operand checking, devices, instruction assembly, disassembly and source line mappings.
- **The Ember compiler** is a Rust library using EmberASM. It owns include resolution, lexing, parsing, name resolution, type checking, layout, monomorphization, lowering, runtime routines, inline assembly validation, code generation and debug information.
- **emberc** is a native frontend. It reads the entry file and supplies project files to the library. It formats diagnostics for a terminal and writes the requested output. For example, the eventual command `emberc ~/dev/main.ember` must work independently of the web app.
- **The WASM adapter** exposes the same libraries. It handles data transfer and browser session state. TypeScript handles browser storage, editor interaction, rendering, device widgets and invoking the adapter. Language rules belong in Rust, including those needed by the inspector.

## Shared contract

The compiler accepts an entry path and a source provider. A browser supplies a virtual project, while a CLI supplies files from a project directory. Include paths like `/lib/math` stay project-relative on both hosts. The library owns inclusion order, repeated expansion, cycle detection, limits and source attribution.

A build retains the completed stages, even when a later stage fails. Expose tokens, AST, type and binding information, specialized functions, assembly, program words, device declarations, symbols, source mappings and diagnostics. Use stable IDs for relationships between objects. Preserve original file locations and distinguish repeated inclusions and specializations. Convert Rust byte offsets to UTF-16 editor ranges at the browser boundary.

## Migration checks

1. Move the encoding helper out of the WASM session and port the assembler. Compare words, errors, symbols, devices and line mappings with the existing assembler tests.
2. Port the Ember stages in dependency order. Use the existing TypeScript implementation as a temporary reference for valid and invalid programs, including the multi-file and debugger cases.
3. Build native and WASM frontends against the same Rust libraries. Compare program images, diagnostics and source mappings for identical input. Run generated images on EmberCPU to check behavior.
4. Switch the browser to the Rust pipeline, retire the TypeScript implementations and verify the inspector, breakpoints, locals, device IO and draft compatibility. Keep native compiler tests runnable with Cargo alone.
