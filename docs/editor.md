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

`expectations()` observes one non-tree grammar pass over the prefix (688 ns
for `SUM(` here). `can_terminate` / `canTerminate` refers to the whole prefix.
Each item has a role and, for fixed or contextual words and punctuation, a
spelling. A role without a spelling denotes an open category. Read `confidence`
before treating an empty set as definitive. For a replacement, take either
neighbor, inspect its kind and parent, and ask at `token.span.start`. Replace
its whole span, not the prefix of the token. At `rev|` both interpretations
remain available. Comments and literals suppress ordinary gap completions;
delimited names expose a name role. No catalog or intent ranking is involved.

At an expression gap `VAR|` offers a variable name or `.`; `VAR.|` offers
the dotted segments `P` and `S`, and `VAR.P|` offers `(`. These suggestions
do not change the diagnostics for an incomplete declaration. At
`T.INV.2T|` and `T.DIST.2T|` only `(` completes the callee; neither
spelling is a [`DEFINE FUNCTION` target in v0.6.0](compatibility.md#dotted-names-after-v050). In `F(ROWS |`
the name's ordinary continuations remain available alongside `COLUMNS`.
At `F(ASC BLANKS |` only `FIRST` and `LAST` fit. To replace an existing
placement word, ask at its start, not after its first letter. After a
`DEFINE TABLE` shape, `EVALUATE` keeps the shape on the query; `VAR`,
`MEASURE`, `COLUMN`, `TABLE` or `FUNCTION` continues the definition section.

`visible`, `definition` and `references` take a live cursor (in Python and
TypeScript, call them on the cursor). They return source-ordered spans, not
reusable declaration IDs. A definition is local, external to the lexical
scope, ambiguous or unknown. A partial inventory is suitable for display only.
Skipped material in the declaration's scope can make the reference list
partial even when an individual use is proven. At a skipped result after
a missing `RETURN`, the completed declaration is visible but locals inside
its initializer have expired. Damage in another statement does not affect
an ordinary VAR confined to this one.
Select the spelling at its start, or use the final gap of a name at EOF.
The scope index shares declaration and reference rules with [analysis](analysis.md);
strict analysis still rejects broken syntax. First visibility on
`VAR x = 1 RETURN F(x, ` measured 807 ns, repeated lookup 110 ns.

Ask `explain` for a zero-based index into the **current** raw diagnostics.
Use the existing [formatters](api.md) for the default message and excerpt.
The detached explanation separates observed and related ranges, a hint and
the same prefix expectations. With grouping enabled, `grouped` gives other
raw indices connected by recovery evidence, not replacements for those rows.
Two nested missing closers at one gap remain separate. Grouped explanation
of the missing RETURN in `VAR x=1\r\nF(x)` took 704 ns here.

In Rust, use `editor.explain_recovery(&doc, index, true)?` when showing
many diagnostics without completions. It reads the retained parse and returns
`RecoveryExplanation` with the same `observed`, `related`, `hint` and `grouped`
fields. There is no `expected` field: skipping the grammar pass is different
from finding no valid continuations. Use `editor.explain(&doc, index, true)?`
when you need expectations at `observed.start`. Both methods refresh on an
update to the same document and reject a different owner, including a snapshot.
Read ordinals again after an update. Python and TypeScript `explain` continue
to include expectations.

`correction(index)` separately verifies one candidate (1.25 us for the
same input). Inspect `changes` (Rust `changes()`) and accept with `apply(doc)`
only after confirmation. Applying the immutable batch twice or to a snapshot
is a caller error. A `Refusal` instead describes a safety decision with a
reason and range. The verifier is deliberately conservative: simple lists,
one identifiable skipped result and simple unclosed names, not operator splits,
swallowed punctuation, invented bodies or speculative spelling changes.
For example, `F(1,` can become `F(1,)` with a verified omitted argument,
but `F(-1` could mean either `F(-1)` or `F()-1`.
It reparses with the original options; a restored result can expose errors
inside previously skipped text, not elsewhere.

`rename` selects the declaration or a proven local use through a live cursor.
Only syntax-valid VARs and parameters qualify. The candidate inventory maps
all declarations and occurrences by edited spans and source order; a change
to a previously external binding also refuses the rename. Quoted local uses
retain their quotes. The same preview/acceptance contract applies. Renaming
`x` to `amount` in `VAR x=1 RETURN F(x,'x')` took 2.33 us including reparse.

## Structural consumers

From the repository root, run `cargo run --locked -p daxparse-editor --example editor`
or `python examples/editor.py` with the [v0.6.0 wheel](../README.md#install-v060).
For the TypeScript example, build the [WASM package](../packages/dax-wasm/README.md#build-and-measure)
and run `node --experimental-strip-types examples/editor.ts` from its directory
(Node 22.6+). For the prebuilt tarball, see the [Node and browser recipes](../examples/cookbook/README.md#node-and-browser).
The examples pair typed `open`/`close` views, fold their multiline interiors,
expand through progressively larger ancestor spans and highlight nonempty
tokens and trivia. A skipped run is highlighted as trivia. Neither its apparent
delimiters nor zero-width missing tokens are offered as real pairs. These
policies are consumer choices and need no new public tree operations.

On 100 repetitions of `EVALUATE {1,2,3}\n`, a cursor + calls query at byte
1200 took 48 ns. Traversing all token lengths took 7.66 us in Rust, 1.19 ms
in CPython and 0.72 ms in Node (100 iterations, warmed). These binding costs
include creation of live views, not just native traversal.

`neighbors()` returns the nearest nonempty spelling on each side (the same
token twice inside it); `calls()` reports callee spans, zero-based positions
and slot states, innermost first. A missing slot value in `F()` is not a
missing expression. Retained separators in skipped calls provide `Partial`
help only; inconsistent nesting gives `Unavailable`, not a known empty list.
See the [Rust](../crates/dax-editor/examples/editor.rs),
[Python](../examples/editor.py) and [TS](../packages/dax-wasm/examples/editor.ts) examples.

## Local measurements

Windows x64, Ryzen 9 5950X, rustc 1.100.1 release, `SUM(Sales[Amount])`.
`cargo run --locked --release -p daxparse-editor --example cost` (median of 15
timed batches, pinned to logical processor 6): warmed reusable lossless
parse 125 ns, cold document 657 ns, cursor + both neighbors + calls 82 ns,
update + calls 259 ns. The separate 1 us warm parse and local lookup goals
are engineering targets, not release gates or end-to-end application latency.

With a malformed `EVALUATE G(1 2)` before and after a run of intact
`EVALUATE F(1,2)` statements, cursor + neighbors + calls in the last intact
statement took 256 ns for 10 statements and 323 ns for 5,000 (separate
unpinned run). The tree indexes skipped runs. Inside a damaged statement,
delimiter recovery can still walk back to the preceding query keyword.

For a batch of independent errors, run
`cargo run --locked --release -p daxparse-editor --example batch_explain`.
Each size uses one query document containing `EVALUATE {1 + }\n` repeated
once per diagnostic. The timer covers only explaining every ordinal with
grouping enabled, consuming hints and grouped ordinals and discarding any
expectations. Document and editor construction are outside the timer; no
correction runs. Medians of five unpinned runs on the Windows host above:

| Diagnostics | `explain` | `explain_recovery` |
| ---: | ---: | ---: |
| 4,000 | 1.046 s | 50.1 us |
| 8,000 | 3.331 s | 101.0 us |

`explain` parses a growing prefix for each error. A test counter at the
grammar frontier recorded zero prefix parses for both recovery-only batches.
These timings are workload-specific: grouping a missing `RETURN`, for example,
can still scan other diagnostic owners.

Binding medians in microseconds (11 batches of 3,000, same inputs as above,
including conversion and cursor creation where applicable; optimized WASM):

| Operation | CPython 3.12 | Node 22 |
| --- | ---: | ---: |
| Cursor + calls | 4.59 | 0.80 |
| Update + cursor + calls | 5.88 | 2.15 |
| Grammar | 15.16 | 13.29 |
| Warm visibility | 4.67 | 0.93 |
| Grouped explanation | 13.78 | 11.16 |
| Correction preview | 7.95 | 6.60 |
| Rename preview | 18.21 | 12.84 |

For ordinary fast paths, build the core separately from `825868d` and
the feature source with `cargo build --locked --release --manifest-path crates/dax-core/Cargo.toml`. Link
`tools/bench/paired.rs` against each `libdax_core.rlib` with `rustc --edition
2024 -O -C lto=thin -C codegen-units=1 --extern dax_core=...`. Alternate
process order on one logical processor and compare the second batch per
workload. Median paired changes over 181 pairs (positive is slower):

| Input | Lossless | Validation | Reduced references |
| --- | ---: | ---: | ---: |
| Short expression above | 0.00% | -3.16% | 0.00% |
| 100-statement query above | +0.08% | -2.59% | -1.30% |

Across three shorter 61-pair rounds, large-query lossless deltas were
+3.28%, -1.32%, -1.25% and reduced-reference deltas were +3.31%, +3.10%,
-2.01%. Neither regression persisted in the longer run. Host load varied;
these small differences are not evidence of a speedup. Ordinary
entry points statically disable the observer and keep reusable buffers.
The WASM package includes the editor: `wasm-release` plus bindgen and the
package's Binaryen flags grew from 201,448 to 288,873 bytes (+43.4%).
