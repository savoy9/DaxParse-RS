# Optional editor assistance

Use one [document](documents.md). Keep its editor across updates, but reacquire
the cursor after every change. The cursor is a **gap**, not the token selected
by `token_at`. Ask only for the facts you need. Consumer sketches:

```rust
let mut editor = dax_editor::Editor::new(&doc);
let caret = editor.cursor(&doc, byte)?;
let calls = caret.calls(&doc)?;
let expected = caret.expectations(&doc)?;
let locals = editor.visible(&doc, &caret)?;
// After inspecting a proposal and getting confirmation:
proposal.apply(&mut doc)?;
```

```python
caret = doc.cursor(offset)
print(caret.calls(), caret.expectations(), caret.visible())
if confirmed:
    proposal.apply(doc)
```

```ts
const caret = doc.cursor(offset);
show(caret.calls(), caret.expectations(), caret.visible());
if (confirmed) proposal.apply(doc);
```

Rust positions count UTF-8 bytes; Python and TypeScript count UTF-16 units.
Never split a scalar. A detached result describes only the source that produced
it. Use live tokens for spelling, syntax facts and replacement spans. A snapshot
is a different owner even if it still has identical text.

`expectations()` observes one non-tree grammar pass over the prefix (640 ns
for `SUM(` here). `can_terminate` / `canTerminate` refers to the whole prefix.
Each item has a role and, for fixed or contextual words and punctuation, a
spelling. A role without a spelling denotes an open category. Read `confidence`
before treating an empty set as definitive. For a replacement, take either
neighbor, inspect its kind and parent, and ask at `token.span.start`. Replace
its whole span, not the prefix of the token. At `rev|` both interpretations
remain available. Comments and literals suppress ordinary gap completions;
delimited names expose a name role. No catalog or intent ranking is involved.

`neighbors()` returns the nearest nonempty spelling on each side (the same
token twice inside it); `calls()` reports callee spans, zero-based positions
and slot states, innermost first. A missing slot value in `F()` is not a
missing expression. Retained separators in skipped calls provide `Partial`
help only; inconsistent nesting gives `Unavailable`, not a known empty list.
See the [Rust](../crates/dax-editor/examples/editor.rs),
[Python](../examples/editor.py) and [TS](../packages/dax-wasm/examples/editor.ts) examples.

## Local measurements

Windows x64, Ryzen 9 5950X, rustc 1.100.1 release, `SUM(Sales[Amount])`.
`cargo run --locked --release -p dax-editor --example cost` (median of 15
timed batches): warmed reusable lossless parse 125 ns, cold document 516 ns,
cursor + both neighbors + calls 98 ns, update + calls 288 ns. Cursor + calls
including conversion: CPython 3.12 `timeit` best of five 2.69 us; Node 22
WASM (bindgen, no wasm-opt) last two 10k batches 1.17 us. Engineering goals,
not release gates or end-to-end application latency.
