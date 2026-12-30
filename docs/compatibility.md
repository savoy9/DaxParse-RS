# Syntax compatibility: DaxParse-RS v0.5.0

[API guide](api.md) · [Cookbook](../examples/cookbook/README.md) ·
[Detailed parity contract](v1.0.1-spec.md)

The target is [tenfingerseddy/dax-parser v1.0.1](https://github.com/tenfingerseddy/dax-parser/tree/eba79a49d92e73aa847d5790768c08d4f774bff7)
(C# implementation and .NET 8 tests), **not** a Power BI engine version.
`UNKNOWN_FN([Missing])` can parse successfully: the parser does not check
the function catalog, resolve model objects, infer types or evaluate results.

## Source kinds

All three APIs use these names. Pass a Rust `SourceKind` in `ParseOptions`,
the exact `sourceKind` string in JavaScript, or `source_kind` in Python.
The kind selects the root even on malformed input; it is not inferred.

| C# kind(s) and Rust equivalents | Shared syntax and leading `=` behavior |
|---|---|
| `Expression` (default), `Measure`, `CalculatedColumn`, `CalculatedTable`, `CalculationItem`, `FormatStringExpression`, `RowLevelSecurity`, `DetailRows`, `DataCoverage` | One expression, e.g. `SUM(T[X])`. No context-specific capability checks. A single leading `=` gives `DAXP1020` unless enabled. |
| `UdfBody` | Lambda, e.g. `(x: SCALAR) => x + 1`, with parameter hints and defaults. No leading-equals option. |
| `Query` | Optional `DEFINE`, `WITH VISUAL SHAPE`, `EVALUATE` statements with optional shape, `ORDER BY` and `START AT`. No leading-equals option. |
| `VisualCalculation` | Expression, e.g. `= RUNNINGSUM([Sales])`. Accepts `=`; visual functions are ordinary calls, not the query shape grammar. |
| `FormulaDefinition` | `MEASURE`, `COLUMN` or `TABLE` header, implicit `name = expression`, bare leading `=` or just an expression. `==` is not a header. |

## Contract and differences

| Area | Pinned behavior | DaxParse-RS v0.5.0 |
|---|---|---|
| Lexing | ASCII bare identifiers; quoted and bracketed names with doubled delimiters; numeric, date and string literals; `//`, `--`, `///`, nested block comments | Same syntax for representable input. Keep the source to recover raw spelling. |
| Expressions and definitions | Operators including `IN` and right-associative power, calls with omitted arguments, rows, tables, `VAR`/`RETURN`, dotted calls, lambdas in their grammar roles, query definitions and annotations | Also accepts `VAR` operands and column variation suffixes. Invalid query `DEFINE` targets produce `DAXP1207`–`DAXP1209`. See [differences](v1.0.1-spec.md). |
| Recovery | Zero-width missing tokens, skipped tokens attached as structured trivia, synchronization at delimiters or statement boundaries | A full Rust parse retains malformed text; diagnostics do not imply failed reconstruction. Validation-only results and bindings do not expose all recovery structure. |
| Known round-trip exception | Trivia-only nonempty `UdfBody` with `max_depth <= 0` can duplicate EOF trivia | Rust preserves the trivia once, keeping the diagnostic. |
| Diagnostics | Lexical and parser codes in source order, duplicates retained; `DAXP1063` is a warning, other emitted codes errors | Compare code, severity and span, not prose. [Default messages](../fixtures/messages.tsv) and [recovery examples](../fixtures/diagnostics.tsv). |
| Limits | Default nesting 256, 1,000,000 lexical elements, 1,048,576 UTF-16 units per candidate including delimiters | Parser uses default lexical limits; custom Rust `LexOptions` affect lexing only. Depth refusal produces `DAXP1007`; a lexical cap produces `DAXL1007` or `DAXL1008` and terminal recovery through EOF. |
| Parse controls | Leading equals off by default; signed depth | Rust `allow_leading_equals`, `max_depth`; JS `allowLeadingEquals`, integer `maxDepth` 0–256; Python `format` accepts kind, `allow_leading_equals` and `max_depth`. [Documents](documents.md) expose all three controls. |
| Text | .NET strings can contain unpaired UTF-16 surrogates | Rust requires valid UTF-8, with 32-bit byte spans. JS rejects lone surrogates. Unpaired units are outside parity; valid supplementary characters are included. |
| Coordinates | Zero-based UTF-16 start and length, end exclusive | JS and Python match; Python string indices do not. Rust stores UTF-8 bytes: convert **both endpoints**. Rust `LineIndex` and formatted binding diagnostics use one-based lines and UTF-16 columns. |

For [migration from v0.2.0](../README.md#changes-since-v020), check query
targets and [local reference resolution](analysis.md#identities-and-uses).
The three new query diagnostics extend the pinned C# catalog. A declaration
link is local to the syntax; it is not a semantic model lookup.

## Upgrading from v0.4.0

The [grammar extensions](v1.0.1-spec.md#rust-grammar-extensions) can turn
previously rejected input into valid syntax and change recovery on incomplete
calls. Refresh stored diagnostics and syntax-based indexes after upgrading.

* `VAR.P` and `VAR.S` can start calls. In calls and `DEFINE FUNCTION`,
  the CST can split and regroup tokens in dotted names: standalone lexing
  ends `T.INV.2T` with `.2` and `T`, but parsing ends it with `.` and `2T`.
* Update exhaustive Rust `NodeKind` matches and binding visitors for
  `AxisPair` (2303) and `SortDirection` (2304). `ROWS COLUMNS` and
  `DESC BLANKS LAST` each occupy one argument, not separate references.
  The [v1 fingerprint encoding](fingerprint-v1.md) has no new wire tags.
* Inspect [table definitions](documents.md) as well as the query for visual
  shapes. A shape before another definition belongs to the table; a final
  shape before `EVALUATE` stays on the query.

## Versions and evidence

The [package release](../README.md#install-v050) and the upstream grammar tag
are separate pins. Use matching release artifacts and their checksums;
pin the Rust git tag and consumer lockfile if using Git. This matrix describes
that release. [Diagnostic helpers](api.md#diagnostic-details)
format the same raw codes and spans.
The matrix is not a promise about future API stability, upgrade cadence or
automatic adoption of later C# or engine features. Check the selected tag's
contract and package declarations when changing versions.

[Differential replay](../README.md#lexer-and-parser-parity) compares tokens,
trees, diagnostics and reconstruction against the pinned implementation on
[fixtures and representable fuzz cases](v1.0.1-spec.md#corpus-and-storage).
It is evidence for syntax compatibility, not proof for every input or an
assertion that Rust editing helpers and Arrow adapters have C# equivalents.
