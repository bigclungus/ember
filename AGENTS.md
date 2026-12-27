# Testing Ember changes

Run only the checks relevant to the change. Start with a regression test for the behavior you changed. Expand coverage when the affected code crosses a component boundary or a failure points to a related component.

For compiler work, use the narrowest applicable command from the repository root.

- Run a focused native regression with `cargo test --locked -p ember-compiler --test native destination_`. Replace the filter or test target to match the change.
- For code generation, inspect emitted EmberASM and execute a small program that exercises the changed path. Verify results as well as the optimization.
- When checking the browser compiler, rebuild with `pnpm build` and run `node --test build/web/compiler.test.js`. Use `--test-name-pattern` before the file path to narrow the selection further. A web build alone does not require running the full web suite.

Skip unrelated areas such as collaboration, chat, and IDE layout for compiler-only changes. Reserve full workspace or web suites for changes that warrant that scope or an explicit request. If an unrelated test fails, mention it separately and stay focused on the requested change.
