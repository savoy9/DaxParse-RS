# Working with a document

Use `dax_core::Document::parse`, `dax_parse.Document` or `new DaxDocument` for
repeated reads. Keep [one-shot and column operations](api.md) for independent
inputs. A document owns one lossless parse. `snapshot()` forks an independent
owner at revision zero; `update` advances once even for identical text.
Detached diagnostic records survive updates. Format them against the original
source. Warnings pass strict construction; errors reject it with diagnostics
(`DocumentError::SyntaxRejected` or `SyntaxError.diagnostics`). Updates recover.

```python
from dax_parse import Document
doc = Document("EVALUATE {1}", source_kind="Query", strict=True)
before = doc.snapshot()
doc.update("EVALUATE")
assert before.is_valid and not doc.is_valid
```

```ts
import { init, DaxDocument } from "@daxparse/wasm";
await init();
const doc = new DaxDocument("1", { strict: true });
const before = doc.snapshot();
try {
    doc.update("1 +");
    console.log(before.source, doc.diagnostics());
} finally { before.free(); doc.free(); }
```

Rust takes an owned `String` and `ParseOptions`; opt into strict validation
with `.into_strict()?`. See the executable `Document` rustdoc example.
The [13 entry kinds](compatibility.md#source-kinds) are unchanged. Effective
options are fixed: expression, leading equals off, depth 256 (allowed 0–256).
Use `allow_leading_equals` and `max_depth` in Rust/Python or `allowLeadingEquals`
and `maxDepth` in TypeScript. Existing TS `render()` remains usable; prefer
`source`. See [migration notes](../README.md#changes-since-v020) for
query diagnostics, reference binding and rename checks.

`root` is a live compilation unit. `walk` includes its starting node;
`ancestors` starts at its parent. In Rust use `root.walk::<Name>().named("net")`
with `dax_core::syntax::Name`, in Python `doc.root.walk(Name, name="net")`
with `dax_parse.syntax.Name`, and in TS `doc.root.walk("Name", {name:"net"})`.
Compare nodes with equality or TS `sameNode`, including after expiry. Reacquire
views and iterators after updates. Python views keep their owner alive and
retain the originating revision even if an update interrupts navigation. Dispose
TS documents explicitly. `token_at` / `tokenAt` enters skipped runs; follow
their `owner_token` / `ownerToken` back to the ordinary token stream. Use each
token's leading trivia, spelling and trailing trivia once to reproduce the input.
Offsets count bytes in Rust and UTF-16 units in both bindings. Python's
`dax_parse.text.to_index` and `to_utf16` convert Python string indices.

Walk `Call` (`"CallExpression"` in TS) and index `arguments` with Rust
`.get(i)`, Python `[i]` or TS `.at(i)`. An `Omitted` slot has no expression;
`Missing` retains a zero-width expression, `Recovered` a damaged one, and
`Present` a normal expression. `F()` has no slots. Inspect `left`, `operator`,
`right` and `operand` rather than guessing precedence from source text.
`walk(ReferenceUse)` projects only actual uses in this subtree. `T[X].[Date]`
has a single use: `T[X]`, with qualifier `T` and member `[X]`. Neither part
nor the suffix is another use. `references()` returns detached records.

For local dependency traversal, ownership and measurements, open
[analysis](analysis.md) on this document instead of reparsing selections.

In `VAR x = 1 RETURN F(x)`, walking the call for uses still resolves `x` to
the enclosing `Variable` declaration, visible after its initializer. A local
parameter is a `Variable` use; `@p` is an external `Parameter` use. A dotted
call is a function candidate, not a resolved dependency. Walk `Function`
(`"FunctionDefinition"` in TS) and inspect `body.parameters`, parameter
hints, defaults, and the lambda body without reparsing fragments. Unlike
ordinary VARs, `DEFINE VAR`s are visible throughout the query, including
earlier initializers. A standalone `'x'` can refer to `x`; `x[C]` cannot.

For queries, walk Rust `syntax::Query`, Python `syntax.Query`, or TS
`"QueryCompilationUnit"`. Its `statements` iterator includes recovered unknown
statements but excludes `DEFINE` and the query-level visual shape.
The `evaluations` iterator gives each `EVALUATE`
with its own table, optional shape, ordering and start-at clause. `define`
owns ordered definitions. In source builds, a `WITH VISUAL SHAPE` separating
a `TABLE` from another definition is the table's `shape`; the final shape
before `EVALUATE` remains the query's `shape`.

In a call, `ROWS COLUMNS` and `COLUMNS ROWS` each occupy one supplied slot.
Walk its expression as `AxisPair` and read `rows_first` (`rowsFirst` in TS).
For `ASC` or `DESC` followed by `BLANKS FIRST` or `BLANKS LAST`, walk
`SortDirection` and read `descending` and `blanks_first` (`blanksFirst` in
TS). These are Boolean methods in Rust and properties in Python and TS.
The words in these phrases do not produce model references. A lone `ROWS`
or `ASC` retains its ordinary name syntax. The parser does not check which
functions accept the phrases.

A row or table's `elements` are direct slots:
the first element of `{{5}}` is `{5}`, not `5`. To extend a projection,
edit the inventory in `tools/generate_syntax.py`, run it with Python 3.10+
and rustfmt, then run `--check`. Consumer builds use checked-in sources.

## Edits

For `DIVIDE([Net], [Units], /* keep */ 0)`, propose a replacement from the
third argument's expression. With `doc` as the owning document:

```rust
use dax_core::syntax::Call;
let call = doc.root().walk::<Call>().named("DIVIDE").next().unwrap();
let fallback = call.arguments().get(2).unwrap().expression().unwrap();
doc.apply_edits(&[fallback.replace_with("BLANK()")])?;
```

```python
from dax_parse.syntax import Call
call = next(doc.root.walk(Call, name="DIVIDE"))
fallback = call.arguments[2].expression
assert fallback is not None
doc.apply_edits([fallback.replace_with("BLANK()")])
```

```ts
const [call] = doc.root.walk("CallExpression", { name: "DIVIDE" });
const fallback = call?.arguments.at(2)?.expression;
if (!fallback) throw new Error("Expected fallback");
doc.applyEdits([fallback.replaceWith("BLANK()")]);
```

The comment stays in place. Replacement strings are raw DAX. Use the existing
quoting helpers for names. A node or token proposal belongs to one owner and
revision. Raw `Edit::raw`, Python `(start, length, replacement)` and TS
`TextEdit` inputs refer to the current source. One batch is atomic; a stale
or foreign proposal rejects the whole batch. Adjacent replacements and ordered
insertions at edges are legal. Only empty insertions are ignored, after
validation. A nonempty replacement still advances even for identical text.
Unlike standalone text helpers, a document ignores a validated empty insertion
inside a replacement. Syntax errors in the result commit as recoverable syntax.

Call `splice(start, count, texts)` on arguments, lambda parameters or row/table
elements. Submit the returned proposal to its document. Use one splice per list:
other edits cannot touch its interior or delimiters. New items are comma-joined;
retained regions keep their spelling and comments. The opt-in guard parses a
candidate in context and rejects lost comments, broken lists, additional
separators, or a row turning into parentheses. For precise manual control use
ordinary ranges instead.

For detached output pass **only raw edits** to `apply_edits_in_span` or
`applyEditsInSpan` with original source, a span (Python pair, TS object),
edits and `Neither`, `Start`, `End` or `Both`. This controls insertion ownership
at selection edges; crossing ranges fail. Rust `BoundaryOwnership`, reusable
buffers and `PatchMap` are unchanged.

`StaleRevision`, `ForeignDocument` and TS `Disposed` mean reacquire the target.
`InvalidInput`, `InvalidOptions`, `InvalidRange`, `LimitExceeded`, `Conflict`
and `UnsupportedSplice` mean correct the input or transaction. Check `.code`
on binding exceptions. Strict rejection uses `SyntaxRejected`.

Keep `nodeAtUtf16` for a detached point record: it uses one native call,
whereas `tokenAt(offset).parent` resolves the point, token and parent. Keep
`syntaxFacts(offset)` for existing callers; the live equivalent is
`tokenAt(offset).facts`. `precedingDirective` remains the TS editor adapter.
