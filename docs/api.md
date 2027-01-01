# Choose a DaxParse-RS API (v0.6.0)

[Install](../README.md#install-v060) · [v0.3.0 cookbook](../examples/cookbook/README.md) ·
[Syntax compatibility](compatibility.md) · [Binding signatures](source-signatures.md)

For one-off inspection, CI or streaming pipelines, use the [standalone CLI](cli.md).
For library use, choose a binding below. The [cookbook signatures](signatures.md)
are pinned to v0.3.0.

Choose **Rust** to walk or transform a complete syntax tree, **TypeScript**
for a browser or Node editor, or **Python** to check a column of formulas.
All three can check a single string. None evaluates DAX or verifies that
names exist in a model.

| Task | [Rust](#rust) | [TypeScript and JavaScript](#typescript-and-javascript) | [Python](#python) |
|---|---|---|---|
| Check syntax | `validate_into` | `validate` (boolean), `parse` (report) | `validate` (report) |
| Inspect tokens | `lex`, `lex_into`, trivia | `lex`, `syntaxFacts`, `doc.tokenAt` | `doc.token_at` |
| List names and function calls | `ReducedReferences::extract` or `ParseArena::references` | `references`, `doc.references()` | `extract_references` |
| Navigate syntax | Full CST, parents, children and typed views | `doc.root.walk`, `doc.nodeAtUtf16` | `doc.root.walk` |
| Edit source | `TextEdit`, `apply_edits`, `PatchMap` | `applyEdits`, `doc.applyEdits` | `apply_edits`, `rename_references` |
| [Format DAX](#format-dax) | `dax_format::format` | `format`, `doc.format` | `format`, `doc.format` |
| Reuse across revisions | `Document`, `ParseArena`, `apply_edits_and_parse_into` | `DaxDocument` | `Document` |
| [Analyze local dependencies](analysis.md) | `dax_analysis::Analysis::new` | `doc.analysis()` | `doc.analysis()` |
| [Inspect a caret or explain an error](editor.md) | `dax_editor::Editor` | `doc.cursor`, `doc.explain` | `doc.cursor`, `doc.explain` |
| [Fingerprint workloads](analysis.md#structural-fingerprints) | `Analysis::fingerprints` | `doc.analysis()?.fingerprints()` | `doc.analysis().fingerprints()` on valid, nonempty input |
| Process Arrow columns | [`dax-arrow`](analysis.md#native-arrow-batches) | No built-in adapter | Five `_arrow` operations including `analyze_arrow` |

Use reference extraction for a flat list of names. Choose a [document](documents.md)
for argument slots, attached comments, repeated queries or revision-checked edits.
Recovery keeps a document navigable, but **analysis** requires valid syntax:
errors reject the request, while trivia alone returns no analysis context.

## Shared terms

**Source kind** selects the grammar entry point. `Measure` expects the body,
not a name and `=`. Use `FormulaDefinition` for a header and `Query` for
`EVALUATE`. The default is `Expression`. See [all 13 kinds](compatibility.md#source-kinds).

A **diagnostic** has a code, severity and span. Valid means no `Error`;
warnings are allowed. A **span** is a zero-based start plus length, end
exclusive. Use UTF-8 bytes in Rust and UTF-16 code units in both bindings.
An **edit** replaces a span in the original revision; length zero inserts.
Submit non-overlapping edits together, then recompute spans before editing
again. A successful splice is not a syntax check.

A **concrete syntax tree (CST)** keeps tokens and **trivia** (including
comments and whitespace), even during error recovery. A trimmed span excludes
exterior trivia, not comments inside the selection. Replace the smallest
token or name you intend to change.

A **reference** is a use, not a definition target. Names are decoded, while
spans select original spelling, including any qualifier. `SUM('Sales'[Amount])`
yields `Function` SUM and `Column` Amount qualified by Sales; `[Tax]` is a
`Measure` candidate. Bare names can be `Table` candidates (even enum-like
arguments), `VAR` and lambda uses are `Variable`, and `@p` is a `Parameter`.
These classifications are syntactic, not proof of lineage. Check diagnostics
before relying on results from recovered input.

## Rust

From the repository root, generate the public reference:

```sh
cargo doc --locked --no-deps -p daxparse-core -p daxparse-analysis -p dax-arrow -p daxparse-editor -p daxparse-format --open
```

The [GitHub archive](releases.md#libraries) contains only the core. Use
[one source](releases.md#rust-package-migration) for all DaxParse dependencies.

| Entry point | Result and lifetime |
|---|---|
| `lex(source, LexOptions)` / `lex_into(source, options, &mut arena)` | Fresh / reused `ParseArena` with tokens through EOF, trivia and lexical diagnostics. Use `token.span.text(source)` for raw text or `token.value_text(source)` for decoded text. |
| `validate_into(source, ParseOptions, &mut arena)` | Read `arena.diagnostics()`; no navigable tree or owners. Test `severity == Severity::Error`, not simply whether the iterator is nonempty. |
| `ReducedReferences::default().extract(source, options, &mut arena)` | For a whole-source name inventory without a CST. Bind the extractor to a local first: the iterator yields `(Reference, TextSpan)` borrowing it and the source. Read diagnostics from the arena; don't look up IDs there. |
| `parse(source, options)` / `parse_into(source, options, &mut arena)` | Fresh arena / root `NodeId`. Keep the original `&str`. Use `root()`, `children`, `descendant_nodes`, `callee`, `argument_slots` (including omissions), `references(source)` and `to_full_string`. |
| `TextEdit::token` / `TextEdit::node` | Token text / trimmed node. Pass edits to `apply_edits` for a new string or `apply_edits_and_parse_into` for new text and syntax. Use `PatchMap` for nested replacements and wrappers. |
| `Utf16Mapper` / `LineIndex` | Convert spans or look up one-based editor positions; invalid boundaries return `None`. |

Reuse arena capacity across calls, **not IDs**. Replacing a parse invalidates
the old IDs even when the implementation can reuse syntax. Use a full parse
for subtree queries, declaration lookup, comments or structural edits.
See [core](../README.md#core) and [rewrite details](../README.md#rewriting-and-editor-positions).

## TypeScript and JavaScript

[Generated declarations](source-signatures.md#typescript) · [WASM package](../packages/dax-wasm/README.md)

Import from `@daxparse/wasm` and `await init()` once before use. Node ESM
reads the packaged binary. In a browser, keep it relative to the module
or [bundle the exported asset](../examples/cookbook/README.md#node-and-browser)
and pass its bytes to `init`. Options default to
`{ sourceKind: 'Expression', allowLeadingEquals: false, maxDepth: 256 }`.

`parse` returns `{ valid, diagnostics }`, **not** a tree. `references`
returns an array, not a persistent handle. Neither implies a tree-free
implementation. `lex` includes EOF; standalone `syntaxFacts` describes
the first token. For repeated reads, construct `new DaxDocument(source, options)`.
`nodeAtUtf16(offset)` returns the token's parent with trimmed and full spans;
`syntaxFacts(offset)` inspects that token. `precedingDirective(offset, marker)`
looks for an attached comment (default marker `@`).

`update(source)` replaces the buffer with the same options; `applyEdits`
accepts `{ start, length, replacement }[]`. Read `render()`, `valid()` and
`diagnostics()` on the new revision. Bad edit ranges throw `RangeError`
without changing the document; syntax errors are diagnostics. Snapshots
remain readable but refer to the old text. Call `free()` in `finally`.
Use `quoteTableName`, `quoteBracketedName` and `quoteStringLiteral` to
escape names and values. `stripComments` adds no spaces; tokens can fuse.

## Python

[Wheel type stubs](source-signatures.md#python) · [Syntax views](source-signatures.md#dax_parsesyntax) ·
[Editor types](source-signatures.md#dax_parseeditor) · [Offset helpers](source-signatures.md#dax_parsetext) ·
[Python package](../crates/dax-py/README.md)

Import `dax_parse`. `validate` returns a dict with `valid`, `error_count`,
`warning_count` and `diagnostics`. `extract_references` returns a list of
dicts with `kind`, `name`, `qualifier` (`None` if absent), `start` and
`length`. Neither exposes a navigable tree. Both take an optional
case-insensitive `source_kind` (default `Expression`).

`apply_edits` takes `(start, length, replacement)` triples, **not** Python
slice indices. Convert both endpoints with `dax_parse.text.to_index` only
when slicing a Python string. Use `quote_table_name`, `quote_bracketed_name` and
`quote_string_literal` for escaping. `rename_references` matches decoded
`Table`, `Column` or `Measure` names with ASCII case folding; `qualifier=`
restricts columns. It checks syntax before and after, and can reject
ambiguous or query-local names. `strip_comments` rejects token-changing
deletions. Transformation errors can raise `ValueError`.

With PyArrow 16+, pass one string column, not a table. `validate_arrow`
returns structs, `extract_references_arrow` lists of structs, and
`rename_references_arrow` / `strip_comments_arrow` strings. Array inputs
give arrays; column streams give `ChunkedArray`. Nulls stay null. Invalid
syntax is report data for validation, but a failed transformation aborts
the batch. Validate and separate invalid rows before renaming.

For [selected analysis fields](analysis.md#costs-and-columns), use
`analyze_arrow(column, ["calls", "edges"])`. Unlike the four operations
above, it returns a non-null struct with `status` (`null`, `empty`, `invalid`
or `valid`) and `diagnostics` for every row. Only valid rows have analysis values.

In v0.6.0, select [`masked_text`](analysis.md#masked-display-text-arrow-only)
in Rust or Python Arrow analysis to display queries without literals or
comments. This is not a scalar fingerprint field or an anonymization tool.

## Format DAX

Formatting requires v0.5.0 or later, not the v0.3.0 cookbook packages.
Format any of the [13 source kinds](compatibility.md#source-kinds)
locally. `format` on text takes the same parse options as a document;
`doc.format` reuses the current parse without changing the source, revision
or live views. Only the proposed result is reparsed for validation.

```python
import dax_parse as dax

doc = dax.Document("sum(T[C])", source_kind="Measure")
assert doc.format(known_functions=["SUM"]) == "SUM ( T[C] )"
assert dax.format("sum(T[C])", "Measure", compact_parentheses=True) == "sum(T[C])"
```

```ts
import { init, DaxDocument, format } from '@daxparse/wasm';

await init();
const doc = new DaxDocument('sum(T[C])', {sourceKind: 'Measure'});
try {
    console.log(doc.format({knownFunctions: ['SUM']})); // SUM ( T[C] )
    console.log(format('sum(T[C])', {sourceKind: 'Measure', compactParentheses: true})); // sum(T[C])
} finally { doc.free(); }
```

Node reads the bundled module. In a browser, `init()` loads the local asset
relative to the module, or `init(bytes)` accepts bundled bytes. No DAX is sent
to a service.

| Python | TypeScript | Default |
|---|---|---|
| `line_width` | `lineWidth` | 100 Unicode scalars (unsigned 32-bit integer) |
| `compact_parentheses` | `compactParentheses` | false |
| `leading_commas` | `leadingCommas` | false |

Supply preferred spellings separately as `known_functions` (iterable of strings)
or `knownFunctions` (string array). Unlisted and document-defined calls keep
their spelling. See the [Rust style and examples](format.md#style).

Syntax errors raise `SyntaxError` with `code` = `SyntaxRejected` and the
document's original `diagnostics` in UTF-16 units. Warnings do not block
formatting. Failed output validation raises `DocumentError` in Python or
`Error` in TypeScript with code `FormatValidationFailed`. Neither error
returns partial text.

## Diagnostic details

| API | Example and result |
|---|---|
| Rust | Iterate `DiagCode::ALL` in catalog order. Use `as_str()` for wire codes and `default_message()` for English text. |
| [JavaScript](../packages/dax-wasm/README.md#diagnostic-details) | After `init()`, call `diagnosticCatalog()` or `formatDiagnostics(source, parse(source).diagnostics, { includeExcerpt: true })`. |
| [Python](../crates/dax-py/README.md#diagnostic-details) | Call `diagnostic_catalog()` or `format_diagnostics(source, validate(source)["diagnostics"], include_excerpt=True)`. |

Use the exact source revision that produced the diagnostics. The formatters
preserve order and spans, adding messages, one-based line and UTF-16 column
positions (exclusive end), and optionally a bounded excerpt with a relative
highlight. Raw reports and Arrow schemas are unchanged. No hints, grouping
or edits are produced.
