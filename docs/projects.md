# Ember projects and the compiler CLI

[Compile](#compile-from-a-terminal) · [Modules](#modules) · [Dependencies](#project-dependencies) · [Workspaces](#multi-project-workspaces) · [GitHub libraries](#github-libraries) · [Tests](#unit-tests)

## Compile from a terminal

On Linux x86-64, download the [standalone compiler](https://github.com/bigclungus/ember/releases/tag/emberc-v0.1.8). It includes the CPU emulator for unit tests.

```sh
url=https://github.com/bigclungus/ember/releases/download/emberc-v0.1.8
curl -fsSLO "$url/emberc-linux-x86_64"
curl -fsSLO "$url/emberc-linux-x86_64.sha256"
sha256sum --check emberc-linux-x86_64.sha256
install -Dm755 emberc-linux-x86_64 "$HOME/.local/bin/emberc"
"$HOME/.local/bin/emberc" --version
```

Add `$HOME/.local/bin` to your PATH to use `emberc` from any directory. In CI, pin both the release URL and the expected SHA-256 in the workflow. Run `emberc --locked --check lib.mbr` and `emberc --locked --test lib.mbr` from the library root. Projects with Git dependencies need a committed `ember.toml` and `ember.lock`. Generate the lock locally by running the same commands without `--locked` first.

To build from source on any supported platform, install stable Rust and Cargo and run the following from this checkout.

```sh
cargo install --locked --path compiler
emberc ~/dev/main.ember
emberc --check ~/dev/main.ember
emberc --emit asm -o - ~/dev/main.ember
emberc --emit json -o build.json ~/dev/main.ember
```

For local development you can also run `cargo run --locked -p ember-compiler --bin emberc -- main.ember`. Local builds need only Rust. Fetching public GitHub dependencies also uses curl. The default output is a little-endian program image next to the source, such as `~/dev/main.bin`. This raw image contains code and data. Use JSON to retain stack configuration, symbols, debug mappings and the compiler stages. Use `--check` to validate without writing a program image. Add `--locked` to prevent lockfile changes. Compilation errors include the filename, line and column and return a nonzero exit status.

The entry file is the virtual `/main`. With the example above, `@!include(/lib/math.mbr)` reads `~/dev/lib/math.mbr`, even inside another included file. Include paths are exact and project-relative. Symlinks that resolve outside the project are rejected. See the [compiler architecture](compiler-architecture.md).

## Compiler errors

The editor and `emberc` report up to 32 distinct errors per build. Click an error to open its file and select the source. The compiler can continue through independent imports, qualified paths, declarations, statements and function bodies. A failed stage stops later stages, so fixing syntax may reveal type errors. Some failures, including missing files and invalid tokens, still stop immediately.

A failed build produces no runnable program. The command line prints file, line and column for each error and leaves existing output files untouched. The compiler API exposes the list as `diagnostics` and keeps the first entry in `error`.

## Modules

Applications start in `main.mbr` or `main.ember` and need a root `fn main()`. The browser shows the entry as `/main.mbr` and keeps its internal project key `/main`. Files with either extension can be mixed in a project. All items are visible through their paths.

```ember
// /main.mbr
mod moduleA {
  mod module1;
  struct SomeType { n: Uint }
}
use moduleA::{module1::SomeType1, SomeType};

fn main() {
  let a = SomeType { n: 20 };
  let b = SomeType1 { n: 22 };
  let answer = moduleA::module1::add(a, b);
}
```

```ember
// /moduleA/module1.mbr
use super::SomeType;
struct SomeType1 { n: Uint }
fn add(a: SomeType, b: SomeType1): Uint { a.n + b.n }
```

- `mod name { ... }` defines an inline module. `mod name;` loads exactly one of `name.mbr`, `name.ember`, `name/mod.mbr` or `name/mod.ember`. Children live under the parent module's directory for either layout. If more than one file matches, the diagnostic lists the conflicting paths.
- Declarations are public by default. Use `moduleA::SomeType` directly or add `use moduleA::SomeType;` at module scope. This makes `SomeType` available locally. Local variables can shadow imported values.
- Use `export` to expose a name to other modules. In `string`, `export ::mem::copySlice;` lets callers use `string::copySlice` and leaves the local scope unchanged. To use the function locally and expose it, write `use ::mem::copySlice;` followed by `export copySlice;`.
- Both directives support nested groups, `as` aliases and `*`. For example, `export allocator::{alloc, free};` forwards two functions. Wildcards include modules as well as other declarations and explicit exports. Local declarations and explicit imports take priority over `use module::*` regardless of order. If wildcards bring both a module and a function named `a` into scope, `a()` calls the function and `a::item` uses the module. If multiple candidates still match, qualify the name or import it explicitly. Conflicting explicit imports and conflicting exports are errors.
- Paths start in the current module. Use `self::` for the current module, `super::` for its parent and a leading `::` for the current application or library root. For example, `use ::mem::alloc;` and `::mem::alloc(4)` both start at that root.
- `use fruit::Banana as _` checks that the item exists and excludes it from `use fruit::*` in this scope. It binds no name. You can still use `fruit::Banana` or import a different `Banana` via another wildcard. The grouped form `use fruit::{*, Banana as _}` works too.
- Put a local library in `lib.mbr` or `lib.ember` alongside the application. Use `use lib::mem::read;` to load a library whose root declares `mod mem;`. Its children start beside the library root. Libraries require no entry point.
- Run `emberc --check lib.mbr` to check a library alone, or use `--emit json` to inspect its analysis. In the browser, select the library file as the entry to check it on its own. Run and Debug are available when building an application.
- In the browser, a repository declared with `@!repo(pkg, https://github.com/owner/project.git)` can supply a library root. Use `use pkg::mem::read;` to import from that pinned repository. For CLI GitHub access place `ember.toml` next to the entry file.

## Project dependencies

Put `ember.toml` beside the entry file (`main.mbr`, `lib.ember`, etc.). In the IDE choose **Dependencies → Create ember.toml** for a template. When opening a parent folder, select the entry for the project you want to build.

```toml
[dependencies]
std = { git = "https://github.com/Centronias/ember-std", rev = "master" }
drivers = { path = "./drivers" }
```

Use `use std::mem::alloc;` or `drivers::keyboard::read()` directly in the source. A path points to a directory containing `lib.mbr` or `lib.ember` under the manifest directory. Absolute paths and parent traversal are rejected. Each library can have its own manifest. Paths in a Git dependency stay inside its pinned repository. Inline `@!repo` and `!@repo` still work. If both forms declare the same alias they must agree.

Git dependencies resolve on first use. A successful compile records each used repository and revision with its exact commit in `ember.lock` (TOML). Commit this file with the manifest. Local dependencies need no pins. Save their source in the project. A lock pins versions, so a fresh machine still needs access to GitHub to fetch the files.

- In a browser workspace, the IDE persists the lock with your files. In a local folder, open a modified `ember.lock` and save it with **Ctrl+S**. **Update libraries** resolves the active project's used revisions again. Save the updated lock to share it.
- `emberc --check main.mbr` reads the same manifest and writes any new pins. Use `--locked` to reject missing pins or `--update` to refresh used revisions. The CLI uses `curl` for unauthenticated public GitHub reads. Without a manifest the CLI only opens local files.

## Multi-project workspaces

Open the folder containing your checkouts. In **Dependencies** choose **Create ember.workspace.toml**, or create that file at the root by hand. This example keeps the workspace settings outside all three repositories.

```text
ember/
  ember.workspace.toml
  sandbox/main.mbr
  sandbox/ember.toml
  std/lib.mbr
  drivers/lib.mbr
```

Keep the published dependencies in `sandbox/ember.toml`.

```toml
[dependencies]
std = { git = "https://github.com/Centronias/ember-std" }
old_std = { git = "https://github.com/Centronias/ember-std", rev = "v0.1" }
drivers = { git = "https://github.com/Centronias/ember-drivers" }
```

In `ember.workspace.toml`, list the member directories in the order you want them in the project picker.

```toml
[workspace]
members = ["sandbox", "std", "drivers"]

[[dependency-overrides]]
git = "https://github.com/Centronias/ember-std"
rev = "master"
path = "./std"

[[dependency-overrides]]
git = "https://github.com/Centronias/ember-drivers"
path = "./drivers"
```

Use **Dependencies → Select project** to choose the entry for builds, debugging and tests. Changes in a dependency recheck the selected project. Go to definition opens editable sibling files. Select a library entry to run its own tests. Press **Ctrl+Space** for suggestions or hover over TOML keys for help. The browser and desktop editors use the same field descriptions for the workspace, package, lock and board files.

- Each dependency name is local to the declaring package. Rules match Git URLs across the dependency graph, including `@!repo` and `!@repo`. The optional `.git` suffix and GitHub name casing do not affect matching.
- The first rule redirects `std` and any transitive request for the same repository at `master` to the local checkout. A missing revision in a dependency means `master`. The explicit `v0.1` request still goes to Git. Use an actual tag or commit in your repository.
- Omitting `rev` in a rule redirects every revision, as shown for `drivers`. Overlapping rules are errors. Paths must name a listed member under the workspace root. An unavailable local library is a build error.
- Two aliases for one checkout, or the same Git repository at the same resolved commit, share definitions and types. Different commits have distinct nominal types, even if their source text matches.
- The selected project's manifest and lock govern its build. Local overrides require no pins and leave existing Git pins intact. Opening a member directory by itself restores standalone resolution. Absolute includes still start in the declaring package.

Run the CLI from the workspace root, or pass the file explicitly from a member. The CLI never searches parent directories.

```sh
emberc --check sandbox/main.mbr
emberc --test drivers/lib.mbr
cd sandbox
emberc --workspace ../ember.workspace.toml --check main.mbr
emberc --check main.mbr  # standalone
```

## GitHub libraries

```ember
!@repo(pkg, https://github.com/owner/ember-libs.git, release/v1)
use pkg::mem::alloc;
```

Use a public GitHub repository with a library root and replace the example owner and repository. The third argument is an unquoted revision. Omit it for `master`, use `HEAD` for the repository’s default branch, or supply a branch, tag or commit SHA. Other single-commit selectors such as `master~1` depend on [GitHub’s commit resolver](https://docs.github.com/en/rest/commits/commits#get-a-commit). An unknown revision fails the build. The existing `@!repo` spelling also works.

- In any module, write `use pkg::mem::alloc;` or call `pkg::mem::alloc(4)` directly. A local declaration or import named `pkg` takes precedence over the repository alias. A leading `::` always starts at the current application or library root. Inside a dependency, `::mem` therefore refers to that dependency’s own `mem` module.
- Repository aliases are separate from module declarations and exports. An application’s aliases do not become available inside a remote library. A library can declare its own dependencies and explicitly re-export their items.
- Each alias selects one repository and revision. Repeating the same declaration is fine. Use separate aliases for different revisions. Both module paths and textual includes stay within the selected revision.
- For textual includes, write `@!include(pkg/std/string)` after declaring the alias. Choose either `std/string.ember` or `std/string/index.ember`. Both layouts also accept `.mbr`. Providing both is ambiguous. Within a remote file, `@!include(/std/mem)` starts at that repository’s root. Aliases of the same repository and revision share the include guard.
- Without a manifest the browser keeps a commit for the current session. Reload or choose **Update libraries** to resolve a branch again. Specify a full SHA in a standalone file for repeatable builds.
- The Rust compiler requests files from the host. The browser contacts GitHub directly for commit metadata, the tree and required blobs. GitHub sees the requested repositories and revisions. No draft text, cookies or credentials are sent. Public API rate limits apply. Only run code you trust.

## Textual includes

Use **New file** to create `/lib/math.mbr` with this content.

```ember
fn double(x: Uint): Uint { x + x }
```

Then put the following in `main.mbr`.

```ember
@!include(/lib/math.mbr)
fn main() { let answer = double(21); }
```

- File directives such as `@!include` belong on their own line at the top level, before or between complete declarations. Ember expands each path at its first occurrence per build. If both `/main` and `/std/string` include `/std/mem`, the compiler reads `/std/mem` once, in either order. Includes inside a function, type definition or `impl` block are errors, even for a path that has already been included. Different files still share one namespace.
- Local paths are absolute, case sensitive and saved in this browser. Use letters, digits, underscores and hyphens, with dots allowed after the first character of a path segment. Extensions are optional. Local paths do not access the host filesystem or network.
- The file picker switches the editor. Unreferenced files stay out of the build. Renaming a file leaves its include sites for you to update. Click a compiler error to open the offending file. The debugger shows the expanded listing with original paths and line numbers.
- Cycles are errors. Each build allows 64 files on the active include stack (including `/main`), 1,024 distinct included paths and 1,000,000 UTF-16 code units of included source.

## Unit tests

Place `@test` before a named, parameterless function at file or module scope. Use a block body returning `()`. For example, put this beside your library code in `lib.mbr` or a module declared from it.

```ember
fn first<T>(items: &T): T = items[0]

@test fn readsFirst() {
  let values = [9, 0]
  assert(first(values[..]) == 9, "expected the first element")
}
```

Select the library entry in the IDE and open **Tests → Run tests**. Select a failure to jump to its source. From a terminal use `emberc --test lib.mbr`. The command returns a nonzero status on a compile error or a failed test. Applications can use the same command with `main.mbr`. The runner skips `main` and tests in imported dependencies. Building a library checks its local test bodies and the generic functions they instantiate. Only Run tests executes them. Application binaries omit test functions.

Each test starts on a fresh EmberCPU with the same initial RAM and statics, independent of the debugger and without board devices. A panic, CPU fault, unexpected halt or exceeding one million instructions fails that test. The runner continues with the next test.

`assert(condition, "message")` also works in ordinary code. It evaluates the `Bool` condition once. Only on failure does it evaluate the `&Char` message and panic. The result type is `()`.
