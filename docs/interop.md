# Calling between Ember and EmberASM

Use an inline `asm` block for a few instructions inside a function, or an `asm fn` to control the whole body. See the [instruction set](assembly.md#instructions) and [calling convention](#calling-convention).

## Embedded EmberASM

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

Write one instruction per line. A semicolon comments out the rest of the line, including any closing brace. Labels are case-insensitive and local to one body. Direct branches must target a label in that body. The only directives available are `@asm:push` and `@asm:pop`. Pass local addresses through input registers or [refer to statics by name](#accessing-a-static-from-emberasm). Inline blocks cannot write PC, SP or F, issue CALL, RET or IRET, or leave unmatched pushes or pops. Raw stores can still corrupt a frame or overwrite code.

An `asm fn` uses the declared signature for type checking and receives arguments directly under the calling convention below. Parameter names describe the signature. Use registers and memory inside the body. There is no automatic frame setup or return. On entry, `[sp]` holds the return address and `[sp + 4]` holds the fourth argument word. Preserve D, E and F and restore SP before `ret`. Return a scalar in A, with narrow values zero-extended. Local subroutines can use CALL and RET. A raw CALL can also name a standalone Ember function, including an [impl function](#calling-an-impl-function-from-emberasm). Local labels take precedence. For interrupt entry preserve all registers your handler and callees may change and use `iret` to restore flags and PC. Every reachable path must return, halt or keep running. The compiler checks fallthrough and leaves the register and stack discipline of raw functions to you.

## Calling an impl function from EmberASM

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

## Accessing a static from EmberASM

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

## Calling convention

The first three argument words travel in A, B and C. After the normal Ember prologue, the fourth starts at [F + 8]. The caller removes stack arguments. Each argument rounds up to whole word slots. Functions spill arguments into contiguous local storage. [F] stores the caller’s F and [F + 4] holds the return PC. Results use A for scalars and A:B for slices. Array, struct, tuple and enum returns use a caller-provided destination in E. D, E and F are preserved. Function pointers use a trampoline through D. The stack has 16384 words by default, including saved registers, argument copies and temporaries. Use static or heap storage for large buffers.

### Constructing a value at its destination

An assignment such as `*ptr = make()` can pass `ptr` in E all the way to the constructor. This also works through an inline callback. For example, a library can allocate storage before invoking the initializer.

```ember
inline fn allocWith<T>(init: () -> T): *T {
  let ptr = alloc<T>(1).ptr
  *ptr = init()
  ptr
}
```

With `alloc` and `String` in scope, both `allocWith(String::empty)` and `allocWith { String::new(32) }` can build the string directly in its heap storage. Passing an already constructed value by value evaluates it before allocation.

The compiler evaluates the destination once, then evaluates field expressions in source order before writing the result. It can forward simple returns through calls, flat structs, tuples and repeated arrays of scalars. It may spill individual fields to preserve the original inputs. Unknown function pointers, raw assembly, multiple return paths and more complex layouts can still need a temporary. Check Live ASM for the actual storage used.
