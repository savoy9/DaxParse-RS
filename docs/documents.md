# Working with a document (unreleased)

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
`source`. No low-level Rust, scalar or Arrow migration is required.

`root` is a live compilation unit. `walk` includes its starting node;
`ancestors` starts at its parent. In Rust use `root.walk::<Name>().named("net")`
with `dax_core::syntax::Name`, in Python `doc.root.walk(Name, name="net")`
with `dax_parse.syntax.Name`, and in TS `doc.root.walk("Name", {name:"net"})`.
Compare nodes with equality or TS `sameNode`, including after expiry. Reacquire
views and iterators after updates. Python views keep their owner alive; dispose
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

In `VAR x = 1 RETURN F(x)`, walking the call for uses still resolves `x` to
the enclosing `Variable` declaration, visible after its initializer. A local
parameter is a `Variable` use; `@p` is an external `Parameter` use. A dotted
call is a function candidate, not a resolved dependency. Walk `Function`
(`"FunctionDefinition"` in TS) and inspect `body.parameters`, parameter
hints, defaults, and the lambda body without reparsing fragments.

For queries, walk Rust `syntax::Query`, Python `syntax.Query`, or TS
`"QueryCompilationUnit"`. Its `evaluations` iterator gives each `EVALUATE`
with its own table, optional shape, ordering and start-at clause. `define`
owns ordered definitions. A row or table's `elements` are direct slots:
the first element of `{{5}}` is `{5}`, not `5`. To extend a projection,
edit the inventory in `tools/generate_syntax.py`, run it with Python 3.10+
and rustfmt, then run `--check`. Consumer builds use checked-in sources.

Keep `nodeAtUtf16` for a detached point record: it uses one native call,
whereas `tokenAt(offset).parent` resolves the point, token and parent. Keep
`syntaxFacts(offset)` for existing callers; the live equivalent is
`tokenAt(offset).facts`. `precedingDirective` remains the TS editor adapter.
