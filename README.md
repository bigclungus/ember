# Ember

[Open Ember](https://apps.clung.us/ember/) to write a program, inspect its compilation to EmberASM, and step through it on EmberCPU. The 32-bit processor is written in Rust and has six general-purpose registers, a status register, a program counter, a stack pointer and unified byte-addressed memory.

## Full-page IDE

The IDE runs Monaco and the Rust compiler, assembler and CPU in your browser. Use Ctrl+P to switch files, Ctrl+Shift+F to search the workspace, F12 to jump to a declaration and F1 for commands. The editor suggests names and snippets. Compiler errors appear inline and in Problems. The entry selector above the editor chooses the root of the Ember build. A standalone assembly tab runs its own program.

Write `///` lines above a declaration. Plain `//` comments between them or before the declaration are ignored. A blank line or `////` divider ends the group. Use a bare `///` for a paragraph break. Hover a name or expand a completion to read docs from the current sources, including libraries. On touchscreens, put the cursor on the name and tap the book in the editing strip. The command palette also has **Show documentation at cursor**.

```ember
/// Returns twice [n].
///
/// See [triple] for the `n * 3` version.
fn twice(n: Uint) = n + n
fn triple(n: Uint) = n * 3
```

Brackets link to a declaration when the IDE can resolve it. Backticks only format code. A blank source line or an ordinary comment separates docs from a declaration. Library authors only need to distribute their source.

Click the gutter or press F9 to toggle a breakpoint. F5 starts or resumes debugging. Step over with F10, into a call with F11 and out with Shift+F11. Use EmberASM above the editor to view generated instructions or save an editable copy. Value evaluates an expression on an isolated CPU. Memory accepts addresses and labels.

In the debugger, **Call stack** lists the current function first. Select a function to inspect its parameters and locals, or select its file and line to visit the call site. The arrow stays on the executing frame. Expand a variable to see its fields, elements, or pointer target. Select an address to highlight that storage in **Memory**. **Statics** shows program-wide values separately. The **Memory** and **Stack** buttons below the registers open the live CPU views, including on phones.

The IDE autosaves browser files. New browser workspaces start with your old playground drafts and ASM slots. If you already used both editors, press F1 and choose **Recover playground files** to copy a saved file without overwriting your work. Clearing site storage removes browser files. Use **ZIP** next to the workspace name in Explorer to download all workspace files with their folder structure, including current editor changes, hardware, and dependency manifests and locks. The archive excludes the chat, generated assembly views, downloaded library caches and files outside the IDE project. Extract the ZIP and choose **Open local folder** to reopen it.

In browsers with a directory picker, Open local folder switches to a separate project. It reads UTF-8 Ember and assembly files up to 1 MB each, skipping hidden and build directories. Save (Ctrl+S) writes the active file explicitly and checks for external edits. Reopen the folder after reloading. Local file names and contents stay out of browser storage. Import and Download are also available without folder access.

A folder can contain several projects. The IDE looks for the shallowest main.mbr, main.ember, lib.mbr or lib.ember, in that order at the same depth. Click **Entry** to switch projects. Modules and local includes resolve from the directory containing the selected entry. For example, opening a parent folder and selecting std/lib.mbr lets mod mem load std/mem/mod.mbr. The sidebar lists directories containing supported source files. Opening a parent folder does not implicitly import sibling projects.

### Live collaboration

Choose **Share → Start sharing → Copy link**. Anyone with the link can edit all IDE workspace files, including unsaved buffers. Share it only with trusted people. Guests open a separate in-memory workspace. Their browser files stay private. The host's browser workspace autosaves as usual. In a local folder, edits stay in the IDE until the host saves them. A remote rename or delete changes the shared file tree and leaves existing files on disk alone.

Up to eight people can join. Change your display name in Share. Select a person to jump to their file and cursor. Colored carets and highlights show other people's positions and selections. Undo and redo target your own typing. Apply or save Hardware to publish the board and any new peripherals together. Draft board forms, debugger state, breakpoints and AI chat are local. Review shared TypeScript before running it.

Keep at least one participant connected. **Stop sharing** revokes the link. Closing the host tab leaves the session available to remaining participants. Guests can choose **Share → Fork to my workspace** and name their copy. This saves the current files and hardware draft in this browser and leaves the session. Later edits are independent. The fork action remains available after sharing ends until the guest closes the tab. Click the workspace name in Explorer to switch between the original browser workspace and saved forks. Download a ZIP for a portable copy.

The server holds temporary signaling messages and encrypted relay packets in memory. It does not store workspace history. The invitation key stays in the URL fragment and client tabs. Direct WebRTC connections use Cloudflare STUN and may reveal network addresses to peers. If a direct connection fails, encrypted updates travel through the same app's HTTP relay.

### Live assembly

Select **Live ASM** on an Ember file to compile after a short pause while editing. The second editor shows the generated assembly beside your code or below it on a phone. Select a source line to find the corresponding instructions. Select instructions to highlight mapped lines in the first corresponding source file. Startup code and some labels have no mapping.

### Optional RelayPool chat

Select Ember or assembly in either editor and press Ctrl+I or tap the sparkle icon. Choose **Sign in with Pocket ID** and confirm the connection in the dashboard tab. Users with dashboard access receive a separate chat session for up to one hour. The RelayPool key stays on the server. Connection settings and conversation stay in memory until reload. Disconnect clears them and revokes the hosted session.

You can also connect your own trusted RelayPool API base (including `/v1`) and token. The endpoint must accept browser requests from the IDE origin, including authorization and JSON headers. Use HTTPS or a local loopback endpoint.

On phones the filename opens file tabs and assembly tools. Tap the code to edit with a single toolbar. Tap **Done** to restore the other controls. Chat occupies the screen and the gear opens model settings.

`Load models` queries `/models`. Chat selects Sol 6.2 with medium reasoning when the relay advertises it. Otherwise both choices default to auto. You can select another model or a custom pool ID and choose a reasoning effort supported by that route. Ask sends the prompt, recent turns, reference excerpts and the indicated code context to `/chat/completions`. Review the scope before sending. Docs only shares no new code. New chat clears earlier turns. Workspace allows reading other project files and diagnostics. Large files are excerpted and Agent mode can request more lines. Agent requires native tool calling and may make up to six model requests per turn. It can search the current manual, read shared code, check a scratch build in a separate worker and offer changes. Review the diff before applying. Local files still require Save.

Each build indexes this manual, the language and assembly guides and examples. The IDE pairs them with live Rust toolchain metadata, symbols and diagnostics. Reload after a release to pick up the new editor and compiler together.

The IDE also indexes [ember-std](https://github.com/Centronias/ember-std) at build time. Type `std::mem::` for suggestions, hover a name for its declaration and doc comments, or use F12 or Ctrl/Cmd-click to open the read-only source. On phones, put the cursor on a name and tap **Go to definition** on the editing toolbar. The standard library snapshot is for reference only. Declare your repository and imports as usual. The snapshot revision appears in the file tree and may differ from a project pin. Unqualified names use a name-based lookup, so prefer qualified paths for ambiguous names.

The build fetches the current master revision with Git. Set `EMBER_STD_REV` to a full commit SHA to reproduce a snapshot. A previously fetched SHA works offline. The build emits `ide-stdlib.json` with source and declarations, and adds the same signatures, docs and locations to the chat reference.

## Compile from a terminal

Install the native compiler from this checkout with stable Rust and Cargo.

```sh
cargo install --locked --path compiler
emberc ~/dev/main.ember
emberc --check ~/dev/main.ember
emberc --emit asm -o - ~/dev/main.ember
emberc --emit json -o build.json ~/dev/main.ember
```

For local development you can also run `cargo run --locked -p ember-compiler --bin emberc -- main.ember`. Local builds need only Rust. Fetching public GitHub dependencies also uses curl. The default output is a little-endian program image next to the source, such as `~/dev/main.bin`. This raw image contains code and data. Use JSON to retain stack configuration, symbols, debug mappings and the compiler stages. Use `--check` to validate without writing a program image. Add `--locked` to prevent lockfile changes. Compilation errors include the filename, line and column and return a nonzero exit status.

The entry file is the virtual `/main`. With the example above, `@!include(/lib/math)` reads `~/dev/lib/math`, even inside another included file. Include paths are exact and project-relative. Symlinks that resolve outside the project are rejected. See the [compiler architecture](docs/compiler-architecture.md).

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

## Byte addressing

The default machine has 1 MiB of memory and a 64 KiB stack. Change the emulator layout in the application entry file.

```ember
@!memory(512 KiB)
@!stack(32 KiB)
```

Specify bytes, KiB or MiB. Sizes must be multiples of four. The stack needs at least eight bytes and must leave room for code. Direct addresses use 20 bits, so 1 MiB is the maximum. For a smaller target use `emberc --target-memory 128KiB --target-stack 4KiB --check main.mbr`. These limits also supply the defaults when directives are absent. The compiler checks the static image and individual frames. Recursion and heap exhaustion still depend on execution. Use the same layout when loading a raw binary. JSON and generated assembly preserve the configuration.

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

## Ember source workspace

**Code** compiles the project from `/main` as you type, whichever file is open. Inspect tokens, an expandable AST, types and frame allocations, generic specializations, EmberASM, or encoded words. Click an output row to select the corresponding source. Hover to highlight a span. Use **Debug** to stop before the first instruction or **Run** to execute. **Edit as EmberASM** copies the generated listing into the independent EmberASM draft after confirming replacement.

### Compiler errors

The editor and `emberc` report up to 32 distinct errors per build. Click an error to open its file and select the source. The compiler can continue through independent imports, qualified paths, declarations, statements and function bodies. A failed stage stops later stages, so fixing syntax may reveal type errors. Some failures, including missing files and invalid tokens, still stop immediately.

A failed build produces no runnable program. The command line prints file, line and column for each error and leaves existing output files untouched. The compiler API exposes the list as `diagnostics` and keeps the first entry in `error`.

### Modules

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
- Both directives support nested groups, `as` aliases and `*`. For example, `export allocator::{alloc, free};` forwards two functions. Wildcards select the target module's declarations and explicit exports. Conflicting names in either set are errors.
- Paths start in the current module. Use `self::` for the current module, `super::` for its parent and a leading `::` for the current application or library root. For example, `use ::mem::alloc;` and `::mem::alloc(4)` both start at that root.
- Put a local library in `lib.mbr` or `lib.ember` alongside the application. Use `use lib::mem::read;` to load a library whose root declares `mod mem;`. Its children start beside the library root. Libraries require no entry point.
- Run `emberc --check lib.mbr` to check a library alone, or use `--emit json` to inspect its analysis. In the browser, select the library file as the entry to check it on its own. Run and Debug are available when building an application.
- In the browser, a repository declared with `@!repo(pkg, https://github.com/owner/project.git)` can supply a library root. Use `use pkg::mem::read;` to import from that pinned repository. For CLI GitHub access place `ember.toml` next to the entry file.

### Textual includes

Use **New file** to create `/lib/math` with this content.

```ember
fn double(x: Uint): Uint { x + x }
```

Then put the following in `/main`.

```ember
@!include(/lib/math)
fn main() { let answer = double(21); }
```

- File directives such as `@!include` belong on their own line at the top level, before or between complete declarations. Ember expands each path at its first occurrence per build. If both `/main` and `/std/string` include `/std/mem`, the compiler reads `/std/mem` once, in either order. Includes inside a function, type definition or `impl` block are errors, even for a path that has already been included. Different files still share one namespace.
- Local paths are absolute, case sensitive and saved in this browser. Use letters, digits, underscores and hyphens, with dots allowed after the first character of a path segment. Extensions are optional. Local paths do not access the host filesystem or network.
- The file picker switches the editor. Unreferenced files stay out of the build. Renaming a file leaves its include sites for you to update. Click a compiler error to open the offending file. The debugger shows the expanded listing with original paths and line numbers.
- Cycles are errors. Each build allows 64 files on the active include stack (including `/main`), 1,024 distinct included paths and 1,000,000 UTF-16 code units of included source.

### Project dependencies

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

### GitHub libraries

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

### Value inspector

In **Code → Value**, enter an expression such as `String::new("abcd")` if the project defines that constructor. Press **Inspect** or Enter. The inspector uses project declarations and initialized statics on a fresh CPU. It skips `main`, so local variables in that function and live debugger state are unavailable. The expression must produce a value within 100,000 instructions.

Expand fields to follow pointers or view array and slice elements. Addresses are decimal byte addresses in the isolated CPU. Offsets are relative to the containing object or the start of the element data. Bytes are shown in memory order, up to 16 per row. The inspector flags cycles, invalid tags and out-of-range addresses. A valid address does not establish ownership or pointer lifetime.

### Ember example

```ember
fn main() {
  let keyboard = 0xE0000 as *Word
  let display = 0xE1010 as *Word
  loop {
    if (keyboard[1] & 1) != 0 {
      let event = keyboard[0]
      let key = (event & 255) as Uint
      if (event & 256) == 0 && key >= 4 && key <= 29 {
        display[0] = (65 + key - 4) as Word
      }
    }
  }
}
```

Run on the starter board and focus the keyboard. The loop checks the ready bit, pops a queued event and translates A through Z key presses into uppercase ASCII in the first display cell. It ignores releases.

### Functions and values

Use PascalCase for types and camelCase for functions and fields. The compiler checks the exact spelling of built-ins. User-defined names follow these conventions by choice.

Use `fn name(parameters): result` for declarations. Ember infers an omitted result from the final expression and explicit returns. A body without a value returns `()`. Write `fn someFun() = 0;` as shorthand for `fn someFun(): Uint { 0 }`. A newline, a closing brace or the end of the file also ends an expression body. See [optional semicolons](docs/optional-semicolons.md).

Unconstrained integer literals default to `Uint`, and negative literals infer `Int`. Write `fn zero(): Byte = 0;` to choose a different result. Caller expectations do not change the inferred type. Methods and generic functions infer a result for each specialization. Add an explicit result to break recursive inference cycles. Entry points and raw assembly functions still default to `()`. A function that never returns can declare `!`. A standalone function name is a one-word function pointer. Use `(arguments) -> result` for its type. Calls check argument types and evaluate left to right. Local variables are mutable, with optional type annotations.

The unit type `()` has one value, also written `()`. It takes zero bytes and uses no argument or return registers. You can bind the result of a call returning unit with `let result = action()` and return it from a generic function. The call still executes. A function of type `(()) -> ()` takes one unit argument. A function of type `() -> ()` takes none. The opaque pointer `*()` keeps its existing restrictions.

### Structs, tuples and enums

`struct Ready` defines a distinct zero-byte type. Struct and enum constructors infer type arguments from their fields, payloads and expected result type. Constructors use declaration names and either positional enum payloads or named fields. Named fields can appear in any order. Use shorthand like `Point { x, y }` for locals of the same name.

```ember
struct Ready
struct Pair<T> { first: T, second: T, state: Ready }
enum Choice<T> { none, one(T), both { items: Pair<T> } }

fn main() {
  let a = 12;
  let a = "banana";
  let pair = Pair { first: a[0], second: '!', state: Ready };
  let choice = Choice::both { items: pair };
  let chars = switch choice {
    Choice::none -> ('?', '?'),
    Choice::one -> (choice.0, '!'),
    Choice::both -> (choice.items.first, choice.items.second),
  };
  let display = 0xE1010 as *Word;
  display[0] = chars.0 as Uint as Word;
  display[1] = chars.1 as Uint as Word;
}
```

On the starter board this prints `b!`. Each `let` creates a new binding after evaluating the initializer. Pointers to a previous local still point to its own slot. Inner blocks restore outer names on exit.

Use `let` to unpack a tuple or fixed-size array. Match the exact shape, including skipped positions. Use `_` to skip a position and `(only,)` for a one-element tuple. A type annotation after the pattern applies to the whole initializer. Slices have a runtime length and cannot be unpacked this way.

```ember
fn main() {
    let (vector, [first, _, last]) = (1, [10, 20, 30])
    let [a, b]: &2 Char = "ok"
    let (first, last) = (last, first)
}
```

The initializer runs once, before the new locals enter scope. They follow ordinary value-copy rules, so changing a bound number leaves the original tuple or array intact. Each name can occur once per pattern.

- Tuples support one to eight elements. Use `(x,)` for a singleton and `(Uint,)` for its type. Parentheses alone group expressions. Access elements with `.0`, `.1` and so on.
- Switch on a named enum value or a pointer to one. For example, `switch self` inside an enum method snapshots `*self` once, so a tuple variant can read `self.0` directly. Cover every variant exactly once or use a final `_` for remaining cases. Each arm sees an independent snapshot under the same name. Its selected payload exposes positional or named fields. Assignments to that copy stay local. All returning arms produce the same type.
- Fields start on word boundaries and consume whole words, except zero-sized values, which take no space. Arrays still pack narrow elements. Enum storage starts with a four-byte tag numbered from zero in declaration order, then enough space for the largest payload.
- Values copy on assignment, parameter passing and return. Pointer and slice fields still refer to the original storage. Recursive types require indirection. Types shows concrete field offsets and tags. Mono shows generic layouts.

### Switching on integers and characters

Use a named `Uint`, `Int`, `Word`, `Byte` or `Char` variable. The CPU compares its value once against each case in order until one matches. A final `_` arm is required for these types. Each arm that returns a value must produce the same type.

```ember
fn decode(key: Uint): Char {
  switch key {
    4 -> 'a',
    40 -> '\n',
    44 -> ' ',
    _ -> '?',
  }
}

fn isEnter(c: Char): Bool {
  switch c { '\n' -> true, _ -> false }
}
```

Integer cases accept decimal, hexadecimal and binary literals that fit the subject type. Only `Int` accepts negative cases. Use single-quoted characters for `Char`. Equivalent values such as `4` and `0x04` count as duplicates. Use `if` for ranges. Scalar arms refer to the original variable, so assigning to it updates the original.

### Generic functions

```ember
fn max<T>(a: T, b: T): T {
  if a > b { a } else { b }
}

fn main() {
  let unsigned = max(2, 7);
  let signed = max(-3, 1);
  let narrow = max<Byte>(2, 7);
  let compare: (Int, Int) -> Int = max;
  let again = compare(-2, -1);
}
```

Ember infers type arguments at each use from the arguments and the expected result, including the expected signature of a function pointer. Given `fn apply<A, B>(x: A, f: (A) -> B): B { f(x) }`, the call `apply(3) { it > 1 }` infers `A = Uint` and `B = Bool`.

When a use leaves a parameter unknown, supply the type arguments or annotate the result. For example, use `Choice<Char>::none` or `let empty: Choice<Char> = Choice::none;`. Type annotations themselves still require all arguments. Inference uses the current expression, so a later use of `empty` cannot supply the missing type.

Type arguments can be any value type, including `()`, arrays, slices, raw pointers and function pointers. They can also refer to the enclosing function’s type parameters. `main` must be concrete.

Ember parses the template once and checks its operations separately for each requested type combination. For example, `max<Bool>(true, false)` fails because booleans do not support ordering. Repeated uses and recursive calls with the same types share a single function. Unused templates produce no instructions. All ordinary functions are checked, including those never called by `main`. The compiler limits expansion to 64 levels and 512 specializations per build.

Open **Mono** to inspect the concrete trees, their EmberASM labels, address ranges and uses. A source breakpoint applies to each specialization of that line. Use the EmberASM listing to stop in just one version. Generated EmberASM marks each function with its concrete signature and a matching end comment. These comments also appear in `emberc --emit asm` output.

### Type aliases and specialized methods

```ember
struct Vector<T> { first: T }
struct Map<K, V> { key: K, value: V }
typealias String = Vector<Char>;
typealias IntMap<V> = Map<Int, V>;

impl<T> Vector<T> { fn get(self): T = self.first; }
impl String { fn code(self): Uint = self.get() as Uint; }
impl<V> IntMap<V> { fn read(self): V = self.value; }
impl Uint { fn bump(self) { *self = *self + 1; } }

fn main() {
    let s = String { first: '*' };
    let entry = IntMap { key: 0, value: s.code() };
    let n = entry.read();
    n.bump();
}
```

Aliases are transparent. `String` and `Vector<Char>` share a layout, constructors, methods and generic specializations. Aliases participate in `use` and `export`. The right side can contain other aliases, including declarations later in the file. Cycles and unused type parameters are errors.

Declare free parameters immediately after `impl`. A concrete receiver needs none. For example, `impl String` and `impl Vector<Char>` address the same type, and `impl<V> IntMap<V>` means `impl<V> Map<Int, V>`. A method on an alias of a builtin applies to every value of that builtin.

Overlapping implementations can add different names. Ember rejects a repeated name if any concrete receiver could match both definitions, even if the method is never used. For example, `Map<Int, V>` and `Map<K, Char>` overlap at `Map<Int, Char>`. Disjoint implementations may reuse names. Supply explicit receiver type arguments on a qualified call if more than one implementation matches.

### Associated functions and cleanup

The [Vec example](examples/vec.ember) prints `ok`. Inside an `impl<T> Vec<T>` block, `Self` refers to `Vec<T>`. Use a bare first parameter `self` for a receiver of type `*Self`. The compiler automatically dereferences the receiver for field access. The same function can be declared individually with `fn Vec<T>.last(self): T { self.elements[self.size - 1] }`.

Call a constructor with `let v = Vec::new(storage[..]);`. The calls `v.first()` and `Vec::first(v)` pass the same address. The receiver is evaluated once and methods can mutate the original. If you already have a pointer, use it directly. Through a function pointer, supply an explicit pointer for `self`.

Associated functions can introduce type parameters after their own name. In `impl<T> Cell<T>`, every method sees `T`. Each method can also declare its own `U`. For a standalone declaration, write `fn Cell<T>.map<U>(...)`.

```ember
struct Something {}
impl Something {
    fn bytes<T>(): Uint = sizeOf<T>()
}
struct Cell<T> { value: T }
impl<T> Cell<T> {
    fn map<U>(self, f: (T) -> U): Cell<U> = Cell<U> { value: f(self.value) }
}
fn main() {
    let n = Something::bytes<Uint>()
    let a = Cell { value: n }
    let b = a.map<Byte> { it as Byte }
    let c = a.map { it > 0 }
}
```

Here `b` is a `Cell<Byte>` and `c` is a `Cell<Bool>`. The receiver supplies `T`. Supply the method's type arguments together or omit them for inference. An explicit qualified call such as `Cell<Uint>::map<Byte>(a) { it as Byte }` works too. Method type parameters cannot shadow those of the enclosing implementation.

The Vec example uses caller-supplied storage. For dynamically allocated storage, call the matching library cleanup function after the last use, including on early returns. There is no automatic destruction, ownership analysis or invalidation of aliases. Copies of a slice or a struct containing a slice can still refer to the same allocation. Free it only once.

### Infix methods

```ember
impl Uint {
  infix fn plus(self, other: Uint): Uint = *self + other;
}
fn main() {
  let n = 30 plus
      3 * 4;
}
```

An `infix fn` takes `self` and exactly one other argument. The standalone spelling `infix fn Uint.plus(self, other: Uint)` works too. The calls `a plus b`, `a.plus(b)` and `Uint::plus(a, b)` all use the same method. Declaring `plus` leaves the `+` operator unchanged.

The method name must start on the same logical line as the end of the receiver. The argument can start on a later line. Infix calls group left to right, after shifts and arithmetic and before comparisons. For example, `a plus b plus c * d == e` means `a.plus(b).plus(c * d) == e`.

### Lambdas

Outside inline callbacks, a lambda compiles to an ordinary one-word function pointer. Its parameters, locals, loops and `return` belong to the lambda. It can use statics and named functions. It cannot capture the caller's locals. Pass data explicitly, for example as a pointer parameter.

```ember
fn apply(n: Uint, f: (Uint) -> Uint): Uint { f(n) }

fn main() {
    let add = { x: Uint, y: Uint -> x + y };
    let positive: (Uint) -> Bool = { it > 0 };
    let a = apply(3, { x: Uint -> x + 1 });
    let b = apply(3) { x -> x + 1 };
    let c = apply(3) { it + 1 };
}
```

Ember infers the result from the last expression and explicit returns. To specify a result, annotate the function pointer as in `positive`. An expected function type supplies missing parameter types. With exactly one expected parameter, omit the header to use `it`. With none, use `{ -> 42 }` or simply `{ 42 }` when a function pointer is expected. Otherwise braces without an arrow still form a block.

A final lambda can follow the argument list. If it is the only argument, `visit({ x -> f(x) })`, `visit() { x -> f(x) }` and `visit { x -> f(x) }` are equivalent. In an `if` or `while` condition, parenthesize a trailing call, for example `if (any { it > 0 }) { ... }`, to distinguish the two blocks.

### Inline functions

Direct calls to `inline fn` expand in the caller after generic specialization. Arguments evaluate once, left to right. A lambda passed directly to an inline callback parameter can read and change surrounding locals.

```ember
inline fn foreach(count: Uint, action: (Uint) -> ()) {
  let i = 0
  while i < count {
    action(i)
    i = i + 1
  }
}
fn sum(): Uint {
  let n = 0
  foreach(10) {
    if it == 2 { return@foreach }
    if it == 6 { return n }
    n = n + it
  }
  999
}
```

Here `return@foreach` skips 2 and `return n` exits `sum` with 13. The label names the call that received the lambda. A loop inside a lambda can use `break` and `continue` locally. Direct recursive inline calls are errors.

Call inline callback parameters directly or forward them to another inline callback parameter. Write `inline fn keep(noinline f: () -> Uint): () -> Uint = f;` to keep a normal function pointer that can escape. Stored callbacks cannot capture locals. Taking the address of an inline function emits a standalone body. Calls through runtime pointers use the usual calling convention. Direct calls to `inline asm fn` expand their assembly with local labels and a local exit for `ret`.

### Function pointers

```ember
static samples: &3 Int = [-5, 2, 3];

fn twice(n: Int): Int { n * 2 }

fn map(items: &Int, transform: (Int) -> Int): () {
    let i = 0;
    while i < items.size {
        items[i] = transform(items[i]);
        i = i + 1;
    }
}

fn main(): () {
    let f: (Int) -> Int = twice;
    map(samples[0..2], f);
}
```

- `sizeOf<T>()` returns a byte count as a `Uint`. A `Byte`, `Bool` or ASCII `Char` takes one byte. A `Uint`, `Int`, `Word`, pointer or function pointer takes four. A slice takes eight. Arrays pack elements at their actual size. A pointer advances by the size of its element.
- `Byte` is unsigned. Literals must fit 0 through 255. Arithmetic wraps modulo 256 and a cast to `Byte` takes the low eight bits.
- `Uint` and `Int` wrap at 32 bits. Literals support decimal, hexadecimal and binary. Positive literals default to unsigned unless the context calls for signed. Signed division truncates toward zero and remainder takes the dividend’s sign. Right shifts sign-extend signed values. Use `as` for explicit conversions between signed and unsigned.
- Comparisons and logical operators yield `Bool`. Use `true` and `false` in conditions. `&&` and `||` short circuit. Use `n != 0` or `n as Bool` for numeric conditions.
- A `Char` is one ASCII value. Literals support `'A'`, `'\0'`, `'\n'`, `'\r'`, `'\t'`, escaped quotes and backslashes. Casting a number to `Char` keeps the low seven bits.
- A fixed array owns consecutive elements without gaps. `let a = [0; 32];` repeats one value. Arrays are copied on assignment and when passed by value. A `*&N T` points to a fixed array. A `&T` is an address and element count. Pass `&a` to a slice parameter or use `a[start..end]` with an exclusive upper bound. Both endpoints can be omitted. Use `.size` and `a[i]`. Out-of-range literal indices on fixed arrays fail at compile time. Other invalid indices and ranges halt the program.
- A string literal normally produces a `&Char` backed by static storage, without a trailing zero. In an array context it can initialize a matching fixed array, e.g. `let msg: &3 Char = "hi\0";`. A top-level `static` with a constant initializer can share memory with an interrupt handler. See [Accessing a static from EmberASM](#accessing-a-static-from-emberasm).
- Use `&x` for an address, `*p` for dereferencing, `1000 as *Uint` for a raw address and `*(p + i)` for a pointer offset in elements. Pointers and slices do not extend storage lifetimes. Do not return a slice into a local array or use an address after its storage is released. Raw addresses can overwrite code.

### Array, slice and pointer syntax

In a type, `&T` is a slice and `&5 T` is an array of five elements. The count must be a positive integer literal. Read nested types from left to right. For example, `&3 &4 Uint` is an array of three rows of four integers each. A slice of those rows has type `& &4 Uint`. In an expression, `&x` takes the address of a value, so `&3` is invalid.

```ember
fn main() {
    let arr: &3 Char = "abc";
    let address = &arr;            // *&3 Char
    let whole: &Char = &arr;       // size 3, same storage
    let tail = arr[1..];           // &Char, size 2
    let first = arr as *Char;      // arr.ptr
    let second = tail as *Char;    // tail.ptr, also &arr[1]
    second[0] = 'B';               // arr now contains aBc
}
```

An address of type `*&N T` converts to `&T` where a slice is expected, including arguments, assignments and return values. Use `arr[..]` to infer a slice without a type annotation. Slices are mutable views. The upper bound of a range is exclusive.

Arrays and slices have two read-only fields. `.size` counts elements and `.ptr` points at the first element. For bytes, multiply the count by `sizeOf<T>()`. Indexing a raw pointer as `p[i]` is equivalent to `*(p + i)`. Only array and slice indexing check the element count. The CPU still checks address alignment, memory range and device permissions.

For older programs, replace `&[T]` with `&T` and `[T; 5]` with `&5 T` in type positions. Array literals, repeated values like `[0; 5]`, indexing and ranges keep their brackets.

### Opaque pointers

`*()` stores one 32-bit address. Use it when a callback needs to carry context of a type that only the callback knows. Convert a typed pointer with `as *()` and cast back to the original pointer type before dereferencing, indexing or doing pointer arithmetic. The cast preserves the address. It does not check the original type or extend the lifetime of the data.

```ember
struct InterruptHandler {
    handler: (*()) -> (),
    context: *(),
}

fn increment(context: *()) {
    let counter = context as *Uint
    *counter = *counter + 1
}

fn main() {
    let count = 41
    let entry = InterruptHandler { handler: increment, context: &count as *() }
    let invoke = entry.handler
    invoke(entry.context)
    // count is now 42
}
```

`(*()) -> ()` is a function taking one opaque pointer and returning unit. `*() -> ()` remains a pointer to a zero-argument function pointer.

### Raw words

A `Word` holds 32 bits in four aligned bytes. Use `*Word` for a hardware register or `&Word` for a slice of display cells. Generated `hardware.mbr` bindings use `Word` for register values and `Uint` for addresses.

```ember
let display = 0xE1010 as *Word
display[0] = 'A' as Uint as Word
let cell = display[0]
let code = (cell & 255) as Uint
```

Words support `&`, `|`, `^`, `<<`, logical `>>`, `==`, `!=` and exact `switch` cases. Shift counts are `Uint`. Literals like `255` can take the expected `Word` type. Typed values require explicit casts. Cast to `Uint` or `Int` for arithmetic or ordering. Casts between these types and `Word` preserve every bit and emit no instructions.

Casting a `Byte` to `Word` fills the upper 24 bits with zeros. A `Bool` becomes `0` for `false` or `1` for `true`.

For a `Word` named `w`, `w as Byte` keeps the low eight bits. `w as Bool` tests all 32 bits and returns `false` only for zero. For example, `0x100 as Word as Byte` yields `0`, while `0x100 as Word as Bool` yields `true`.

### Explicit casts

Ember checks each `as` independently. Only the following direct conversions are available.

| Source | Allowed destinations |
| --- | --- |
| `Bool` | `Uint`, `Int`, `Byte`, `Word` |
| `Byte` | `Uint`, `Int`, `Char`, `Bool`, `Word` |
| `Char` | `Byte`, `Uint`, `Int` |
| `Int` | `Uint`, `Word`, `Byte`, `Char`, `Bool` |
| `Uint` | `Int`, `Word`, `Byte`, `Char`, `Bool`, `*T` |
| `Word` | `Uint`, `Int`, `Byte`, `Bool` |
| `*T` | `Uint`, `*U` |
| `&N T`, `&T` | `*T` |

Use `Uint` for numeric addresses. For example, `true as *Uint` fails to compile. Writing `true as Uint as *Uint` explicitly produces address 1. Dereferencing that pointer faults because a word needs four-byte alignment.

Arrays and slices can yield a pointer to their exact element type. To reinterpret a raw address, use `src.ptr as *Byte` or `src as *Char as *Byte` for a character slice. This drops bounds information. To keep bounds checks, convert each element as in the copy loop below. Equal element widths do not permit a cast between slices.

The implicit conversion from `*&N T` to `&T` still works where a slice is expected.

### Unit tests

Place `@test` before a named, parameterless function at file or module scope. Use a block body returning `()`. For example, put this beside your library code in `lib.mbr` or a module declared from it.

```ember
fn first<T>(items: &T): T = items[0]

@test fn readsFirst() {
  let values = [9, 0]
  assert(first(values[..]) == 9, "expected the first element")
}
```

Select the library entry in the IDE and open **Tests → Run tests**. Select a failure to jump to its source. From a terminal use `emberc --test lib.mbr`. The command returns a nonzero status on a compile error or a failed test. Applications can use the same command with `main.mbr`. The runner skips `main` and tests in imported dependencies. Ordinary builds omit test functions. Run the tests to check their bodies.

Each test starts on a fresh EmberCPU with the same initial RAM and statics, independent of the debugger and without board devices. A panic, CPU fault, unexpected halt or exceeding one million instructions fails that test. The runner continues with the next test.

`assert(condition, "message")` also works in ordinary code. It evaluates the `Bool` condition once and panics with the literal message if false. The result type is `()`.

### Heap and panics

```ember
fn main() {
    let src = "abc";
    let dest = heap()[..src.size];
    let i = 0;
    while i < src.size {
        dest[i] = src[i] as Byte;
        i = i + 1;
    }
}
```

Ember provides `heap(): &Byte`, which returns the same writable slice on every call. It starts after code, literals and initialized statics and ends at the aligned start of IO or the stack. The compiler reserves no allocator metadata. Avoid using this region directly when a library manages it.

Allocation and release are library operations. For a library with a `mem` module, import `use std::mem::{alloc, free};` after declaring the repository alias. The library determines alignment, failure behavior and which arguments `free` accepts.

Each function name in a module has one definition. A typed allocator `fn alloc<T>(count: Uint): &T` can delegate to a separately named `allocBytes`. In `let words: &Uint = alloc(4);` Ember infers `T` from the expected slice. Without that context, use `let words = alloc<Uint>(4);`.

`panic()` and `panic("message")` have type `!` and stop execution without unwinding. The optional message must be a string literal. The Ember debugger shows the reason and source line. Bounds errors also panic. You can define your own function named `panic` for explicit calls. Runtime checks still use the builtin. When run as standalone EmberASM, the generated HALT stops the CPU without the source diagnostic.

### Embedded EmberASM

```ember
fn rotateLeft(value: Uint, count: Uint): Uint {
    asm(a = value, b = count) -> a {
        rol a, b
    }
}

fn writeByte(ptr: *Byte, value: Byte) {
    asm(a = ptr, b = value) {
        mov byte [a], b
    }
}

asm fn rotateRaw(value: Uint, count: Uint): Uint {
    rol a, b
    ret
}

fn main() {
    asm { disableint }
    let bits = rotateLeft(1, 4);
    *(4000 as *Uint) = rotateRaw(bits, 2);
    writeByte(4001 as *Byte, 0xff);
}
```

Inline inputs are single-word scalars or pointers. Ember evaluates them left to right, then loads the specified registers A through E. Use each input register once. The optional `-> reg` reads a register as a `Uint`. Use `as` to convert it. Without an output the block produces `()`. A, B, C and status flags can change. The compiler saves D and E when the block uses them as inputs or destinations.

Write one instruction per line. A semicolon comments out the rest of the line, including any closing brace. Labels are case-insensitive and local to one body. Direct branches must target a label in that body. The only directives available are `@asm:push` and `@asm:pop`. Pass addresses through input registers. Inline blocks cannot write PC, SP or F, issue CALL, RET or IRET, or leave unmatched pushes or pops. Raw stores can still corrupt a frame or overwrite code.

An `asm fn` uses the declared signature for type checking and receives arguments directly under the calling convention below. Parameter names describe the signature. Use registers and memory inside the body. There is no automatic frame setup or return. On entry, `[sp]` holds the return address and `[sp + 4]` holds the fourth argument word. Preserve D, E and F and restore SP before `ret`. Return a scalar in A, with narrow values zero-extended. Local subroutines can use CALL and RET. A raw CALL can also name a standalone Ember function, including an [impl function](#calling-an-impl-function-from-emberasm). Local labels take precedence. For interrupt entry preserve all registers your handler and callees may change and use `iret` to restore flags and PC. Every reachable path must return, halt or keep running. The compiler checks fallthrough and leaves the register and stack discipline of raw functions to you.

### Calling an impl function from EmberASM

Inside a raw `asm fn`, use `call Foo::bar` to call a method or associated function by its Ember name. A method takes `self` as a pointer in A. Here `probe` already receives `&f` in A, so it can call `bar` immediately. The `Uint` result comes back in A.

```ember
struct Foo { x: Uint }

impl Foo {
    fn bar(self): Uint = self.x + 1
}

asm fn probe(p: *Foo): Uint {
    call Foo::bar
    ret
}

fn main() {
    let f = Foo { x: 41 }
    assert(probe(&f) == 42, "method call failed")
}
```

- For a type in a module, use its full path, such as `call devices::Foo::bar`. Inside `impl Foo`, a raw method can use `call bar`. Local assembly labels take precedence. Use `Foo::bar` instead of `Foo.bar` or `Self::bar`.
- Supply the arguments yourself following the [calling convention](#calling-convention). An associated function without `self` gets its first explicit argument word in A. Inline `asm { ... }` blocks forbid `call`.
- A raw call needs an existing standalone body. For a generic type, `call Foo<Uint>::bar` can find an already emitted specialization, but the assembly call alone cannot create it. Use a non-generic Ember wrapper to request the specialization explicitly.

For example, given a generic `Foo<T>` with the same method, define `fn barUint(p: *Foo<Uint>): Uint = p.bar()` and use `call barUint` with the pointer in A.

### Accessing a static from EmberASM

In both `asm fn` and inline `asm`, `mov a, myStatic` loads the address of the static. Use `mov a, [myStatic]` to read a word and `mov [myStatic], a` to write one. For a single byte use `mov a, byte [flag]` or `mov byte [flag], a`. Offsets are in bytes.

```ember
static myStatic: Uint = 42
static ptr: *Uint = &myStatic

asm fn address(): *Uint {
    mov a, myStatic
    ret
}

asm fn write(value: Uint) {
    mov [myStatic], a
    ret
}

fn main() {
    assert(address() == ptr, "wrong address")
    write(7)
    let current = asm -> a { mov a, [myStatic] }
    assert(current == 7, "wrong value")
}
```

A raw `asm fn` receives its first argument word in A. Here `write(7)` puts 7 in A before the store. With a pointer static, `mov a, ptr` gives the address of the pointer slot, `mov a, [ptr]` reads the pointer, and a subsequent `mov a, [a]` reads the pointed-to word.

Static names follow Ember module scope, including imports and paths such as `device::counter`. Local labels, registers and the `byte` keyword take priority. Use `self::counter` for the current module or `::counter` for the root to avoid a collision. Inline register inputs are Ember expressions, so `asm(a = myStatic)` passes the value and `asm(a = &myStatic)` passes its address.

A static initializer can take the address of a named static, even one declared later. It cannot read the stored value.

Raw `call` checks the target only. If `foo` is a `Foo`, `mov a, foo` puts its address in A. A subsequent `call usesBar` can still compile even if the function expects a `*Bar`. The caller is responsible for argument types, register placement and result storage.

### Calling convention

The first three argument words travel in A, B and C. After the normal Ember prologue, the fourth starts at [F + 8]. The caller removes stack arguments. Each argument rounds up to whole word slots. Functions spill arguments into contiguous local storage. [F] stores the caller’s F and [F + 4] holds the return PC. Results use A for scalars and A:B for slices. Array, struct, tuple and enum returns use a caller-provided destination in E. D, E and F are preserved. Function pointers use a trampoline through D. The stack has 16384 words by default, including saved registers, argument copies and temporaries. Use static or heap storage for large buffers.


**Debugger** holds a snapshot independent of subsequent edits. Click an executable listing row to toggle a breakpoint at its first instruction. **Step** executes an instruction. **Step line** steps over calls on the current line. **Step into line** follows calls into Ember or raw assembly functions. **Step out** runs until the current call returns to its caller. All three pause at breakpoints, stops, faults or after 10,000 instructions. In a compiled run, **Locals** walks active frames using F. Hover underlined variable references to see live values. During frame setup or teardown and at interrupt boundaries a complete call chain may be unavailable.

The Ember project, EmberASM draft and pane split persist locally. Ember reads previous drafts, slots and display preferences on the same browser and origin. Symbols, source mappings and breakpoints live in the current session. Editing a transferred listing removes its source mapping for future runs. Loading that listing as plain assembly still supports instruction stepping, labels and memory inspection.

## Board hardware

Open **Hardware** from Explorer or the circuit board icon. The board opens in a tab beside your source files. Choose a device or memory bank in Explorer, or use the component picker above the board. Switching tabs keeps the selected component and its draft settings. For a TypeScript peripheral, use **Open** in its settings to jump to the source file.

The workspace root file `board.toml` defines the simulated hardware. Click it in Explorer to open Hardware. Choose **Source** to edit TOML directly and **Visual** to preview the same draft. Use **Apply** or **Save board** to commit it. Source saves preserve comments and formatting. Changing settings visually can rewrite the file, and the IDE asks before discarding custom formatting. Invalid TOML stays in Source with an error. If a folder opens with a broken board, repair and save it before running. **New workspace** starts without a board or devices. Use the circuit board icon to create one. The welcome example includes its own board file.

Older browser projects migrate to TOML. A local folder with only `board.json` can still load it. **Save board** writes `board.toml` and leaves the old JSON untouched. If both exist, only TOML is loaded. Remove the old file from Git once you have verified the migration.

For Git, commit the root `board.toml` alongside the Ember source and any TypeScript peripherals. The version 1 TOML records the clock, I/O boundary, peripheral paths, parameters, address windows, IRQ assignments, memory banks and port connections. A path like `/devices/counter.ts` starts at the workspace root. Each device's TypeScript file defines its registers and behavior. Save those files too. Live CPU and memory contents are excluded. Ember and EmberASM programs use the board’s register addresses. Importing a driver cannot add devices. To update older programs, replace source declarations with register accesses. Use GPIO pins for switches and lamps, read queued keyboard events and write display cells as words.

- **Overview** shows CPU addresses, device memory ports and interrupt lines. Select a row or either end of a connection to edit it. On phones, the component picker above the editor replaces the sidebar.
- **Add hardware** lists device templates, memory and workspace peripherals. Choosing a template and saving creates a new TypeScript file, even when another instance exists. **Save & open TypeScript** takes you directly to that file. Select an existing file instead to share its definition across instances. Select a device to assign its register address and optional interrupt line. Connect each memory port to a bank by name. The CPU writes a mapped bank at its base address. The device sees the same bytes starting at offset zero.
- **Register reference** shows the byte offset, CPU address, access mode and function of each register on the selected device. Expand rows for bit fields and reset values. The Text720 reference also shows the palette and both page addresses. The IDE reads literal TypeScript register declarations and their trailing comments without running the file.
- **Save board** or **Ctrl+S** in Hardware writes `board.toml` to a local folder. The IDE asks before including edits to linked peripherals. Running a demo leaves local changes unsaved. Save the board and the demo program separately to keep both.
- In the browser workspace, **Apply** saves the board alongside the browser files. **Board files → Export TOML** downloads a copy for a local project. Copy every linked TypeScript file to its matching path too. Older browser boards migrate into the browser workspace.
- A dot marks unsaved changes. **Revert** returns to the last applied board. **Clear board** followed by a save creates an empty board with default CPU settings and keeps your source files.
- **Examples** lets you inspect a preset or run it immediately. **Run keyboard demo** creates an assembly file and loads the starter board. Focus the keyboard and type letters. Esc releases focus.

The default board reserves the area from `0xE0000` up to the stack (or the end of memory without a stack). The board compiler stops the Ember heap at the start of that region. For smaller memory layouts move the I/O start and devices below the stack. Device registers take aligned, 32-bit word accesses. Byte transfers, unconnected addresses in that region and writes to read-only registers fault. Inspecting a register in the debugger does not consume a queued key. Address offsets below count bytes.

| Starter device | Base | IRQ | Registers |
| --- | --- | --- | --- |
| Keyboard | `0xE0000` | 1 | Read +0 to pop an event, +4 for status (bit 0 available, bit 1 overflow), +12 for queued count. +8 control bit 0 enables the IRQ, bit 1 clears overflow and bit 2 discards queued events. Full queues drop the incoming event. |
| Display | `0xE1000` | | +0 columns and +4 rows, +8 cursor index, +12 bit 0 shows cursor, +16 cell 0 then one word per cell in row order. Low byte ASCII, next two bytes RGB332 foreground and background (0 selects the default), bit 24 inverse, bit 25 underline. |
| GPIO | `0xE2000` | 2 | 32 pins. +0 levels, +4 output latch, +8 direction (0 switch, 1 lamp), +12 IRQ mask, +16 pending bits, +20 rising and +24 falling masks. Write ones to pending to acknowledge. |
| Timer | `0xE2100` | 3 | +0 and +4 ticks low and high, +8 interval, +12 control (bits 0 run, 1 repeat, 2 IRQ), +16 pending. Write 1 to pending to acknowledge. Set interval before enabling. Missed periods coalesce. |
| Speaker | `0xE2200` | | +0 frequency in Hz (initially 440), +4 bit 0 gate. Click **Enable audio** in the debugger. Output is muted when execution pauses or stops. |
| RTC | `0xE2300` | 4 | +0 and +4 Unix seconds low and high. +8 and +12 absolute alarm, +16 bit 0 arms, +20 pending. Write 1 to pending to disarm. Tracks browser time at refresh, with guest writes adjusting only this instance. |

Timers follow virtual time, one tick of the board clock per CPU step, including interrupt entry. Pausing freezes that clock. The starter runs at 50,000 virtual steps per second with a 1,000 Hz timer. Host speed and browser scheduling affect how fast the simulation runs. The RTC samples wall time separately.

### TypeScript peripheral SDK

The IDE expands presets and older board files into ordinary workspace files. This includes the keyboard, character display, GPIO, timer, speaker, RTC and Text720. No template is selected by the simulator at runtime. Edit the linked TypeScript, then run again. Removing a connection keeps its source file. Opening a local folder stages any migrated files for review. Save the board to write them.

- Import `settings` from `./sdk` to read the instance's numeric parameters from Hardware. A single definition may serve multiple instances with different settings.
- Use `buffer: { offset: 16, words: 480 }` for a contiguous word window after four registers. The renderer reads `snapshot.buffer`. Offsets are in bytes. Overlapping and out-of-range windows are rejected.
- Optional `controls` connect browser input and output. Set `keyboard: true` for key events, `switches: { pins: 'pins', direction: 'direction' }` for a bit panel or `tone: { frequency: 'frequency', enabled: 'enabled', wave: 'square' }` to bind audio to registers. The `status(regs)` callback supplies a line of debugger text.

**Hardware → Examples → Run 720p demo** creates a fresh `text720.mbr` and selects a 27 MHz virtual board. The Ember program fills the back page and requests a flip. The `frames` variable counts handled vblank interrupts. Assembly is confined to the interrupt wrapper and enabling interrupts. Expand the canvas or inspect registers and memory from the debugger. Snapshot reads have no device side effects.

Choose **Hardware → Examples → Counter in TypeScript** and save the board. This creates a commented `counter.ts` and selects a companion Ember program that polls the configured registers. Press **Run** to try it. Leave IRQ blank for polling. **Board files → Download SDK types** saves `sdk.ts` for an external TypeScript editor. The IDE transpiles individual modules on load and reports syntax errors. Only explicitly connected, approved files run. Trust them as site code with network and storage access. A worker separates execution from the UI and provides no security sandbox.

- Export one `definePeripheral` as default and import its helpers from `./sdk`. Register offsets are byte offsets. Use `rw32`, `ro32`, `wo32` or `w1c32` with offset and optional reset value. A single level IRQ per instance uses `irqLine()` and the boolean returned by `comb`.
- Return cloneable state from `initial`. Keep `comb` pure. It may override register reads and drive IRQ. `risingEdge` receives the previous state and registers plus writable copies `next` and `nextRegs`. Automatic register writes and write-one-to-clear masks already apply to the copies. Respond to `read`, `write`, canvas `input` (Y high 16, X low 16), or check `edges.has(name)` for a named `clock(hz)`. Coincident clocks commit together. Device logic runs only on events.
- Add a bank and wire the named `ramPort(16, minimumBytes)` or `ramPort(32, minimumBytes)` to it. `port.read(byteOffset, beatCount)` and `port.write(byteOffset, valueOrUint32Array)` enqueue DMA bursts. Each element represents one native beat. Collect completion with `port.take()` before the next request. It returns undefined while busy, then one Uint32Array. Use a separate port for each concurrent operation.
- Private memory has no CPU window. Mapped memory such as VRAM uses word accesses above I/O start. Shared memory aliases a guest RAM range below I/O start. The guest owns buffer allocation. CPU data transfers compete with DMA. Instruction fetches, stack operations and IRQ vector reads use internal RAM. One or two lanes grant one beat each per interval. Arbitration rotates per grant or gives fixed priority to the CPU, then devices in wiring order. Reads completing together see old data before writes commit in grant order. CPU memory requests resume on the cycle after the response. Wait states and hardware interrupt entry consume cycles without retiring instructions.
- `render(ctx, snapshot)` runs in a separate worker with copies of state, register values and attached memory. Repaint the whole canvas. Keep simulation state out of module globals. Presentation may skip snapshots. Virtual clocks do not depend on browser frame rate. Host throughput limits wall-clock speed.

**Ember bindings** in the running board downloads `hardware.mbr`. Include it once with `@!include(/hardware.mbr)` alongside the entry file. The generated `std::mmio::read32` and `write32` use existing inline assembly for one explicit word transfer per call. If your project defines `std`, merge the mmio module into that namespace. The generated `device0`, `device1` and subsequent modules follow SDK device order. For example, `device0::write_page(1)` queues a flip on Text720. Re-export after changing the map.

### Text720 register map

The preset uses 80 × 45 cells with 8 × 8 ASCII glyphs doubled to 1280 × 720. Two 7200-byte pages start at 0xE1000. Pack two cells per word, earlier cell low. Cell bits 0 through 7 select the glyph, 8 through 11 the foreground and 12 through 15 the background. The color table holds 16 RGB888 words. The model groups a 60 Hz frame into 24 active intervals and one blank interval. It fetches the selected page in a burst during blanking. An incomplete fetch holds the last image. This approximates scanout for driver development.

| Byte offset from 0xE0000 | Meaning |
| --- | --- |
| 0 | Bit 0 enables display, bit 1 enables cursor |
| 4 | Read bits 0 blank, 1 flip queued, 2 active page, 3 fetch missed |
| 8 | Cursor cell index, row first |
| 12 | Write 0 or 1 to queue a page for the next blank |
| 16 | Bit 0 enables vblank IRQ (line 1 on preset) |
| 20 | Bit 0 pending, write 1 to acknowledge |
| 24 | Vblank count |
| 64 through 124 | Palette entries 0 through 15 |

### Keyboard driver

Read DATA once per event. Bits 0 through 7 contain a USB keyboard usage ID. A through Z are 4 through 29, 1 through 0 are 30 through 39, Enter is 40, Backspace 42, Tab 43, Space 44 and right, left, down, up are 79 through 82. Bit 8 marks release. Bits 9 through 13 mark Shift, Ctrl, Alt, Meta and repeat. The keyboard keeps its interrupt pending while the queue has data. The browser supplies physical key codes where available. Software keyboards synthesize press and release for a limited set of text input.

Hardware IRQs and INT share the same writable vector words. For IRQ 1, the CPU reads the handler address stored at byte address 8 and jumps there. For IRQ n, store the address at `4 + 4 * n`. The lowest enabled pending line wins. Use a stack and enable interrupts after installing handlers. The Ember web board build leaves all 256 entries zeroed after a jump at address 0. A driver installs its own raw entry point with a function pointer store. Raw handlers must preserve the registers they use and exit with IRET. Ordinary functions return with RET and can be called by the raw handler.

```ember
asm fn keyIRQ() {
    @asm:push a, b, c, d, e, f
    call onKey
    @asm:pop f, e, d, c, b, a
    iret
}

fn onKey() {
    let event = *(0xE0000 as *Word)
    let key = (event & 255) as Uint
    if (event & 256) == 0 && key >= 4 && key <= 29 {
        *(0xE1010 as *Word) = (65 + key - 4) as Word
    }
}

fn main() {
    *(8 as *() -> ()) = keyIRQ
    *(0xE0008 as *Word) = 1
    asm { enableint }
    loop { asm { wfi } }
}
```

For EmberASM, lay out the table yourself. This example installs IRQ 1 at runtime, then reads one event per interrupt.

```asm
jmp start
@asm:data 0, 0
start:
  mov a, keyIRQ
  mov [8], a
  mov a, 1
  mov [0xE0008], a
  enableint
wait: wfi
  jmp wait
keyIRQ:
  push a
  mov a, [0xE0000]
  pop a
  iret
```


### Waiting for an interrupt

`WFI` (opcode 43) advances PC once and parks the CPU until a hardware IRQ can be serviced. The IDE shows **Waiting**. Board clocks, timers and inputs keep working, but the CPU retires no instructions while parked. Run continues automatically on an IRQ. Stepping a parked CPU advances the board one cycle.

If an IRQ is already pending at `WFI`, the CPU enters the handler immediately. In both cases `IRET` resumes at the following instruction. Acknowledge the device in the handler to prevent repeated delivery. With interrupts disabled or inside a handler, `WFI` acts like `NOP`. It never changes the interrupt mask. `HALT` still requires a reset.

### Shared interrupt handlers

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

### Software interrupts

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

### Backlog

- Build a drag-and-drop physical board editor with basic physics and snap-in slots for components. Explore Bevy and WebAssembly.

- Explore automatic freeing of locals.
- Explore additional Git hosts and offline library storage.
- Prototype a language server and execution outside the browser.
- Explore generic constraints.
- Add visibility rules for module items.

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
| `CALL` | `CALL addr` | Push the next PC and jump to addr. In a raw `asm fn`, [call an impl function](#calling-an-impl-function-from-emberasm) with `call Foo::bar`. |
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
| Program slots | The working draft is saved in browser local storage; four numbered slots can be explicitly saved and opened. Storage is local to this browser and can be cleared. |
| SP / stack | PUSH subtracts four and POP adds four. The stack is enabled by default and grows downward. SP starts at the memory size (1048576 by default). With the default layout a push at 983040 overflows and a pop at 1048576 underflows. Faults leave state unchanged. They preserve flags except POP S. Ordinary memory operations can overwrite stack words. Devices, explicit code and data cannot occupy the reserved range. |
| Memory / PC | 1,048,576 bytes by default, shared by program and data. Stores can overwrite code. Instruction fetches and 32-bit transfers require addresses divisible by four. Words are little-endian. Ordinary instructions write their result then advance PC by four, including when writing PC. Jumps, CALL and RET set PC directly. Invalid memory access or instruction encoding stops without advancing PC. Zero is not a valid instruction. |
| Load / Step / Run | Load resets the CPU and loads the program; editing requires loading again. Step executes one instruction. Run stops on HALT, an error or when PC reaches or passes the end of the loaded program. HALT requires Load / reset before running again. |
| Arithmetic / S bit 1 | ADD, SUB and MUL write the low 32 bits and continue. A wrap sets S bit 1 for JO. Otherwise they clear it, as does successful DIV. This flag update also applies when S is the destination. Division by zero faults without changing state. |

## Debugger

Load a program and open **Debugger** beside **EmberASM** to see the registers and flags while stepping or running.

- **Memory** shows decimal row addresses. Add the column offset to get the byte address. Select **Word** for four-byte steps or **Byte** for single-byte steps. Jumping to an unaligned address switches to bytes. Enter a decimal address or label to jump there. **Follow PC** tracks the next instruction.
- **Stack** shows the reserved words (983040 to 1048575 by default) unless `@conf:noStack` is present. The stack grows downward. **Follow SP** tracks the top occupied word. An empty stack has SP equal to the memory size.
- Choose **DEC**, **HEX**, **ASCII** or **ASM** for the grid. Select a word to inspect all four formats together. Arrow keys move the selection within the grid. Selecting a word or jumping to an address turns off following.
- Writes flash even when the value stays the same. Inspecting a keyboard register leaves queued events available to the program.
- Each view remembers its own **Rows** setting in this browser. **Auto** fits the available height.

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
20-bit absolute byte target starting at bit 8. See [instructions.rs](src/instructions.rs)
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

Run all native tests and the browser tests with

```sh
cargo test --locked --workspace
pnpm test
```

`pnpm test` rebuilds first and runs the compiled tests in Node against
the same modules and WASM used by the page. On the Clungus host, publish
a successful build with `clungus-app publish ember dist`.

The browser adapter `ember-cpu-web` builds `ember_cpu_web.wasm`. The old address uses a separate redirect in `deploy/legacy`, published with `clungus-app publish toy-cpu deploy/legacy` after verifying Ember. Ordinary releases only need to publish `ember`.
