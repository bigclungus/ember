> Historical design note. See the [Ember language reference](../README.md#functions-and-values) for the implemented behavior.

# Builtin types for Ember

Design proposal only. Today `web/language.ts` parses `uint`, pointers and unit. It immediately turns `true` and `false` into numbers. In `web/analysis.ts`, comparisons, logical operators and unary minus also produce `uint`. All IO names have type `*uint`. A negative value currently displays as its unsigned bit pattern.

## Proposed representation

Keep a single 32-bit word for each scalar, pointer, argument and local. Unit has no data. This preserves pointer arithmetic, the call frame and every existing EmberASM instruction.

| Type | Meaning | Suggested debugger display |
| --- | --- | --- |
| `uint` | Unsigned 32-bit word, wrapping arithmetic | `4294967295` |
| `int` | Two’s complement signed word, wrapping arithmetic | `-1` |
| `bool` | False or true, stored as 0 or 1 | `true` |
| `char` | One ASCII value from 0 through 127 | `'A' (65)` |
| `*T` | A word address, one level of indirection per star | `*char @ 31712` |

```ember
io key: textin = textin(_);
io display: textout = textout(32);
io light: lamp;

fn poll_key() {
    let c: char = *key;
    *light = c == '\n';
    *display = if c == '\n' { ' ' } else { c };
}

fn main() {
    let delta: int = -7 / 2;
    let negative: bool = delta < 0;
    *light = negative;
    loop { poll_key(); }
}
```

## First implementation

1. Give literals distinct AST kinds. Recognize `bool` and `char` in types, casts, pointer types and highlighting. Support single ASCII characters plus `'\0'`, `'\n'`, `'\\'` and `'\''`. Reject invalid escapes, empty or multi-character literals and non-ASCII text. Preserve original spans.
2. Make comparisons, logical operators and `!` produce `bool`. Keep short circuit evaluation. I recommend requiring booleans for conditions and logical operands. Existing numeric truth tests would need `x != 0` or `x as bool`. Define `as bool` as nonzero, including reads through pointers to noncanonical words. Use explicit casts for numeric use of a boolean.
3. Give lamps and switches type `*bool`, text devices `*char`. Keep IO direction checks. A valid ASCII value can still fault on output. EmberCPU accepts printable ASCII or 0 to clear a cell. Keyboard input can also return newline, and 0 means no input. Reject out-of-range character literals. For dynamic integer conversions and raw pointer loads, a simple possible rule is to mask to seven bits. This would silently truncate values and needs a deliberate decision.
4. Introduce `int` with contextual integer literals. Default unconstrained positive literals to `uint`, negative ones to `int`. Allow `-2147483648` as a signed literal. Require an explicit cast for mixed signed and unsigned operands. Converting between the two preserves bits. Signed division truncates toward zero, remainder follows the dividend, division by zero faults, and the minimum signed integer divided by -1 wraps to itself.
5. Share type information between analysis, generated code, the Types panel, hover values and Locals. Keep raw memory and register displays available. Check recursive calls, arguments passed on the stack, interrupt handlers and values read through aliased pointers. Update existing examples and tests that assume numeric booleans.

## EmberCPU feasibility

Addition, subtraction, multiplication, equality and left shift already have the right word results. Signed ordering, division, remainder and arithmetic right shift require different code generation. The existing instructions suffice.

- Flip bit 31 on both operands before unsigned comparison.
- For a signed right shift, form a mask of all ones for negative inputs and zero otherwise. XOR with that mask before and after logical right shift. This also sign-fills for counts of 32 or more.
- For division, compute unsigned magnitudes with `(x XOR mask) - mask`, divide, and restore the sign using the XOR of the two sign masks. Remainder is `x - quotient * y` in wrapping arithmetic.

After `pnpm build`, run `node docs/signed-arithmetic.mjs`. This standalone EmberASM probe exercises 324 input pairs on the actual WebAssembly CPU, including signed extremes, zero divisors and large shift counts. It uses D and E as scratch registers. A compiler helper would have to preserve those registers under the calling convention. Start with compiler helpers and measure code size before adding CPU instructions.

Strings and arrays require separate decisions about layout and length. The current word-sized integer types already cover all addresses, so a separate address-sized integer is unnecessary for now.
