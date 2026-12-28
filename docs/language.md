# Ember language reference

Start with a file named `main.mbr` or `main.ember`. Execution begins in `fn main()`. See [projects](projects.md) for modules and dependencies, or [assembly interop](interop.md) for low-level code.

[Functions](#functions-and-values) · [Structs and enums](#structs-tuples-and-enums) · [Generics](#generic-functions) · [Methods](#associated-functions-and-cleanup) · [Lambdas](#lambdas) · [Pointers and slices](#array-slice-and-pointer-syntax) · [Casts](#explicit-casts) · [Heap](#heap-and-panics)

## Functions and values

Indent Ember and EmberASM with two spaces per level. Use PascalCase for types and camelCase for functions and fields. The compiler checks the exact spelling of built-ins. User-defined names follow these conventions by choice.

Use `fn name(parameters): result` for declarations. Ember infers an omitted result from the final expression and explicit returns. A body without a value returns `()`. Write `fn someFun() = 0;` as shorthand for `fn someFun(): Uint { 0 }`. A newline, a closing brace or the end of the file also ends an expression body. See [optional semicolons](optional-semicolons.md).

Unconstrained integer literals default to `Uint`, and negative literals infer `Int`. Write `fn zero(): Byte = 0;` to choose a different result. Caller expectations do not change the inferred type. Methods and generic functions infer a result for each specialization. Add an explicit result to break recursive inference cycles. Entry points and raw assembly functions still default to `()`. A function that never returns can declare `!`. A standalone function name is a one-word function pointer. Use `(arguments) -> result` for its type. Calls check argument types and evaluate left to right. Local variables are mutable, with optional type annotations.

The unit type `()` has one value, also written `()`. It takes zero bytes and uses no argument or return registers. You can bind the result of a call returning unit with `let result = action()` and return it from a generic function. The call still executes. A function of type `(()) -> ()` takes one unit argument. A function of type `() -> ()` takes none.

## Annotations

Use `@name` or `@name(arguments)` before a declaration at file or module scope. Ember recognizes [`@test`](projects.md#unit-tests) on functions and [`@invalid(...)`](#reserved-representations) on structs. Unknown names are errors. File directives such as `@!repo` and return labels such as `return@foreach` have separate syntax.

## Structs, tuples and enums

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
- If every variant has no fields, compare values of the same enum with `==` or `!=`. For example, `if state == State::Running { counter.value = 1 }`. Use `match` or `switch` for enums with payloads.
- Switch on a named enum value or a pointer to one. For example, `switch self` inside an enum method snapshots `*self` once, so a tuple variant can read `self.0` directly. Cover every variant exactly once or use a final `_` for remaining cases. Each arm sees an independent snapshot under the same name. Its selected payload exposes positional or named fields. Assignments to that copy stay local. All returning arms produce the same type.
- By default, fields occupy whole words and zero-sized values take no space. Arrays pack narrow elements. An enum normally stores a four-byte tag followed by space for its largest payload. Tags start at zero in declaration order.
- Values copy on assignment, parameter passing and return. Pointer and slice fields still refer to the original storage. Recursive types require indirection. Types shows concrete field offsets and tags. Mono shows generic layouts.

### Pattern matching

Use `match` to name the payload of a variant. The subject is evaluated once. A value gives you copies of its fields. A pointer to an enum gives you pointers into the original storage. The subject keeps its name and type in either case.

```ember
enum Option<T> { Some(T), None }

fn readOrZero(n: Option<Uint>): Uint = match n {
  Option::Some(value) -> value,
  Option::None -> 0,
}

impl<T> Option<T> {
  inline fn getOrInsert(self, init: () -> T): *T {
    if let Option::None = self { *self = Option::Some(init()) }
    let Option::Some(value) = self else { panic("empty") }
    value
  }
}
```

Here `self` is a pointer, so `value` in `getOrInsert` has type `*T`. Use that pointer only while the enum is alive and still holds the matched variant. Ember does not enforce this.

- Cover every variant or finish with `_ -> ...`. All arms that yield a value must agree on its type.
- Name each field or ignore it with `_`. For example, `Event::Move { point: (x, y), buttons: _ }` unpacks a tuple. Fixed arrays also work inside payloads.
- `if let` makes bindings available in the success block. `let ... else` makes them available for the rest of the enclosing block. Its failure block must leave control flow, for example with `return`, `continue` or `panic(...)`.
- `match` also accepts the integer and character cases supported by `switch`. For a `Bool`, cover `true` and `false` or use a fallback.

### Reserved representations

`@invalid` promises that a bit pattern never occurs in a valid value. Ember can use that pattern to store an empty variant in the space of the payload. This is called a niche.

```ember
@invalid(Self { t: 0 as *T })
struct NotNullPtr<T> { t: *T }

enum Maybe<T> { None, Some(T) }

fn main() {
  assert(sizeOf<Maybe<NotNullPtr<Uint>>>() == 4, "zero encodes None")
  assert(sizeOf<Maybe<*Uint>>() == 8, "raw pointers allow zero")
}
```

Use a single primitive or pointer field. Write a constant of type `Self` using that field's name. The pattern can use literals, casts and fixed sizes known at declaration time. Repeat the attribute for distinct reserved values. An annotated wrapper uses its field’s size, so a wrapped byte occupies one byte. **The programmer maintains this invariant.** Construction and mutation insert no checks. A zero pointer in the example can make `Some` read back as `None`.

Ember chooses each concrete enum layout separately. With one single-field payload variant and enough reserved patterns, the other variants take patterns in declaration order. The payload starts at offset zero. Unused patterns pass to enclosing enums. `Bool` reserves byte values 2 through 255, so `Maybe<Bool>` uses 2 for `None` and `Maybe<Maybe<Bool>>` uses 3 for the outer `None`. Both occupy one byte. If there are too few patterns, Ember keeps a separate tag.

## Switching on integers and characters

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

## Generic functions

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

Even when nobody calls a generic function, Ember checks its body for unresolved names, incorrect argument counts on known functions and incompatible types it can establish from declarations. For example, if `head` is declared as `Option<Node<T>>`, `head.next` is an error even before the compiler knows `T`. The checker follows fields through type aliases and checks constructor payloads against declared types. It also checks arguments inside calls on unknown receivers. Run `emberc --check lib.mbr` to check the library and its local tests. Use `emberc --test lib.mbr` to execute them. Operations that depend on the concrete types, such as looking up a method on `T`, are checked when a call requests a specialization. For example, `max<Bool>(true, false)` fails because booleans do not support ordering. Repeated uses and recursive calls with the same types share a single function. Unused templates produce no instructions. All ordinary functions are checked, including those never called by `main`. The compiler limits expansion to 64 levels and 512 specializations per build.

A source breakpoint applies to each specialization of that line. Use the EmberASM listing to stop in just one version. Generated EmberASM marks each function with its concrete signature and a matching end comment. These comments also appear in `emberc --emit asm` output.

## Type aliases and specialized methods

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

## Associated functions and cleanup

The [Vec example](../examples/vec.ember) writes `ok` to RAM at addresses 4000 and 4001. Inside an `impl<T> Vec<T>` block, `Self` refers to `Vec<T>`. Use a bare first parameter `self` for a receiver of type `*Self`. The compiler automatically dereferences the receiver for field access. The same function can be declared individually with `fn Vec<T>::last(self): T { self.elements[self.size - 1] }`.

Use `::` to name an associated function through a type, including in standalone declarations and function values. Use `.` on a value for a field or a method with a `self` parameter.

Call a constructor with `let v = Vec::new(storage[..]);`. The calls `v.first()` and `Vec::first(v)` pass the same address. The receiver is evaluated once and methods can mutate the original. If you already have a pointer, use it directly. Through a function pointer, supply an explicit pointer for `self`.

Associated functions can introduce type parameters after their own name. In `impl<T> Cell<T>`, every method sees `T`. Each method can also declare its own `U`. For a standalone declaration, write `fn Cell<T>::map<U>(...)`.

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

## Pointer wrappers with `@deref`

Mark a method with `@deref` to choose which pointer the compiler uses for `*p`. The method can have any name. It takes only `self` and returns a raw pointer. It can use the type parameters of its `impl` but cannot declare its own.

```ember
struct Ptr<T> { raw: *T }

impl<T> Ptr<T> {
  @deref
  inline fn get(self): *T = self.raw
}

fn main() {
  let n = 40
  let p = Ptr { raw: &n }
  *p = *p + 2
  assert(n == 42 && &*p == &n, "write through")
}
```

Each `*p` in this example means `*p.get()`. The compiler evaluates the receiver once per access. Use `inline` to expand the method at the call site. Ordinary methods work too.

For `p.field` and `p.method()`, Ember tries the wrapper first. If the member is missing it follows the annotated method to the target, including through nested wrappers. Overlapping hooks, lookup cycles and chains longer than 32 steps are errors.

One explicit `*` removes one layer. If `q` points to a `Ptr<Uint>`, then `*q` gives the wrapper and `**q` gives the integer. Pass `p.get()` or `&*p` when a function needs a raw pointer. The programmer is responsible for pointer validity and cleanup.

## Infix methods

```ember
impl Uint {
  infix fn plus(self, other: Uint): Uint = *self + other;
}
fn main() {
  let n = 30 plus
      3 * 4;
}
```

An `infix fn` takes `self` and exactly one other argument. The standalone spelling `infix fn Uint::plus(self, other: Uint)` works too. The calls `a plus b`, `a.plus(b)` and `Uint::plus(a, b)` all use the same method. Declaring `plus` leaves the `+` operator unchanged.

The method name must start on the same logical line as the end of the receiver. The argument can start on a later line. Infix calls group left to right, after shifts and arithmetic and before comparisons. For example, `a plus b plus c * d == e` means `a.plus(b).plus(c * d) == e`.

## Lambdas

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

## Inline functions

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

## Function pointers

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
- A string literal normally produces a `&Char` backed by static storage, without a trailing zero. In an array context it can initialize a matching fixed array, e.g. `let msg: &3 Char = "hi\0";`. A top-level `static` with a constant initializer can share memory with an interrupt handler. See [Accessing a static from EmberASM](interop.md#accessing-a-static-from-emberasm).
- Use `&x` for an address, `*p` for dereferencing, `1000 as *Uint` for a raw address and `*(p + i)` for a pointer offset in elements. Pointers and slices do not extend storage lifetimes. Do not return a slice into a local array or use an address after its storage is released. Raw addresses can overwrite code.

## Array, slice and pointer syntax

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

## Unit pointers and raw words

A `*()` is a four-byte pointer to the zero-sized value `()`. Reading `*p` or `p[i]` produces `()`. Writing `()` evaluates the operands but touches no bytes at the target. Every offset has the same address because the element size is zero. Generic code such as `dest[i] = src[i]` works for unit elements.

Use `*Word` to carry a raw address in a callback. Dereferencing it accesses four bytes and adding one advances four bytes. Cast back to the original pointer type before accessing the context. The cast preserves the address and does not extend the data's lifetime.

```ember
struct InterruptHandler {
  handler: (*Word) -> (),
  context: *Word,
}

fn increment(context: *Word) {
  let counter = context as *Uint
  *counter = *counter + 1
}

fn main() {
  let count = 41
  let entry = InterruptHandler { handler: increment, context: &count as *Word }
  let invoke = entry.handler
  invoke(entry.context)
  // count is now 42
}
```

`(*()) -> ()` is a function taking a pointer to unit and returning unit. `*() -> ()` remains a pointer to a zero-argument function pointer.

## Raw words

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

## Explicit casts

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

Arrays and slices can yield a pointer to their exact element type. To reinterpret a raw address, use `src.ptr as *Byte` or `src as *Char as *Byte` for a character slice. This drops bounds information. To keep bounds checks, convert each element as in the [heap example](#heap-and-panics). Equal element widths do not permit a cast between slices.

The implicit conversion from `*&N T` to `&T` still works where a slice is expected.

## Heap and panics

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

`panic()` and `panic("message")` have type `!` and stop execution without unwinding. The optional message accepts any `&Char`, including a literal, a subslice or a function result. `assert(condition, message)` evaluates the message only on failure. Keep the slice valid until the CPU halts. The debugger reads at most 4096 characters of a runtime message from RAM. The Ember debugger shows the reason and source line. Bounds errors also panic. You can define your own function named `panic` for explicit calls. Runtime checks still use the builtin. When run as standalone EmberASM, the generated HALT stops the CPU without the source diagnostic.

See also [unit tests](projects.md#unit-tests) and [documentation comments](ide.md#documentation-comments).
