# Optional semicolons in Ember

This experiment changes Ember statement boundaries. EmberASM is unchanged. Run `cargo test -p ember-compiler --test native spike` to exercise the examples and a two-file program.

```ember
fn main() {
    let separate = 10
        - 3; // A separate expression. The binding still holds 10.
    let explicit = 10 \
        - 3
    let implicit = 10 -
        3
    let words = [explicit; 8]
    *(4000 as *Uint) = words[7] + implicit
}
```

Both continued expressions evaluate to 7. This program writes 14 to address 4000.

* A complete expression ends at a newline. A leading dot can still continue a method chain. A leading binary operator needs an explicit continuation on the previous line.
* A final `\` joins the next physical line. Spaces and tabs after it are fine. The compiler keeps the original line numbers for errors and debugging.
* An operator waiting for its argument already continues the expression. This includes an infix method name. An infix name itself must be on the same logical line as the receiver.
* A newline after `return` means a bare return. Use a trailing backslash or start the return expression before the newline to wrap it.
* The last expression supplies the block value even with a newline before the closing brace. Use an explicit semicolon to discard it or end the block with a separate `()` expression. Semicolons can also separate statements on a single line.
* Repeated arrays keep the existing `[value; count]` syntax.

## Before release

Existing programs that wrap before an operator can change behavior. Move the operator to the previous line or escape that newline. The same applies to a wrapped return value.

The temporary header scan for modules, aliases and IO handles ordinary declarations. Review boundaries around file directives, multiline types, absolute paths and error recovery before enabling this grammar by default.
