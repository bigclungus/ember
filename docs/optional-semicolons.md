# Optional semicolons in Ember

This is a grammar experiment on top of the infix method branch. It leaves EmberASM alone. It demonstrates a two-file executable without semicolons, including an IO declaration, an import, a type alias, an expression-bodied method, a repeated array, and a write through a pointer. Run `cargo test -p ember-compiler --test native spike` to reproduce it.

## Proposed rules

* A completed statement ends at a newline. An unfinished expression continues on the next line. Put a binary operator or infix name at the end of the first line. A leading dot can continue a method chain.
* Treat a newline immediately after `return` as a bare return. To wrap a return value, start it on that line, e.g. with an opening parenthesis.
* Keep the last expression as the value of a block even with a newline before the closing brace. To discard that value, end the block with a separate `()` expression. Explicit semicolons can still discard values or separate statements on one line.
* Allow `[0: 8]` for eight zeroes. Keep `[0; 8]` as an alternative. This is a separate syntax choice from statement boundaries.

## What still needs work

The prototype splits ambiguous prefixes at newlines. In the current compiler the following writes 7. The prototype writes 10, because the second line becomes a discarded negative literal.

```ember
fn main() {
    let n = 10
        - 3;
    *(4000 as *Uint) = n;
}
```

Moving the minus to the previous line gives 7 on both. A release should diagnose ambiguous breaks instead of silently changing existing programs. Preserve clear statement starts like `*p = value`. Test unary minus, dereference, address-of, calls, indexing, trailing lambdas and absolute paths. The experiment still permits an unambiguous leading plus. Decide whether to require consistent operator placement and whether to relax line rules inside parentheses.

Module collection, alias scanning and IO ordering need to agree on boundaries before the expression parser runs. The temporary header scan covers ordinary cases only. Replace it with a shared rule that also handles file directives, multiline types and error recovery. Check source spans, including external modules and the value inspector. Audit existing multiline returns and expression continuations before enabling the syntax by default.
