# Building and testing Ember

For just the native compiler, follow the [CLI instructions](projects.md#compile-from-a-terminal). The browser app also needs Git to fetch the standard library.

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

Run all native tests and the browser tests with

```sh
cargo test --locked --workspace
pnpm test
```

`pnpm test` rebuilds first and runs the compiled tests in Node against
the same modules and WASM used by the page.

## IDE reference

The [reference builder](../deploy/reference.mts) reads the user guides in `docs/`, the built-in reference and the examples. Update the guide list there when adding a new user guide. Run `pnpm test` to check the packaged reference.

The build fetches the current `master` revision of [ember-std](https://github.com/Centronias/ember-std) with Git. Set `EMBER_STD_REV` to a full commit SHA to reproduce a snapshot. A previously fetched SHA works offline. The build emits `ide-stdlib.json` with source and declarations, and adds the same signatures, docs and locations to the chat reference.

## Architecture and plans

[Compiler architecture](compiler-architecture.md) · [Backlog](backlog.md)
