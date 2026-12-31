# DaxParse-RS

DaxParse-RS lets you parse, validate, analyze, format and rewrite DAX locally.
It does not evaluate DAX or resolve names against a semantic model.

The library is built on a core parsing engine ported to Rust from the C# project
[tenfingerseddy/dax-parser](https://github.com/tenfingerseddy/dax-parser).
The parser preserves the original source text, including comments and whitespace.

**[Install v0.6.2 and migrate Rust packages](#changes-since-v061)** · **[v0.6.1 packaging](#changes-since-v060)** · **[Install v0.6.0](#install-v060)**

For a quick check, [extract the CLI](docs/releases.md#standalone-cli)
and add its directory to `PATH`. The default input is an expression; pass
`--query` for a complete query.

```sh
daxparse check -e 'SUM(Sales[Amount])'
daxparse refs --query -e 'EVALUATE { VAR.P(Sales[Amount]) }'
daxparse analyze --select metrics,dependencies,l2 -e 'VAR x = [Sales] RETURN x + 1'
```

For library use, [choose an API](docs/api.md), [reuse a document](docs/documents.md)
or [check syntax compatibility](docs/compatibility.md). See the [binding declarations](docs/source-signatures.md)
for Python and TypeScript. The [cookbook](examples/cookbook/README.md)
and [its declarations](docs/signatures.md) intentionally target **v0.3.0**.

| Module | Use |
|---|---|
| [`daxparse`](docs/cli.md) | Standalone CLI for validation, inspection, analysis, [JSONL and Arrow IPC pipelines](docs/cli.md#batch-pipelines) and [interactive assistance](docs/cli.md#interactive-assistance) |
| [`daxparse-core`](crates/dax-core) | Dependency-free `no_std` + `alloc` Rust lexer, CST parser, navigation, span patches and editor positions |
| [`daxparse-analysis`](docs/analysis.md) | Local dependencies, metrics, [structural fingerprints](docs/analysis.md#structural-fingerprints), literal inventories and inspection templates |
| [`dax-arrow`](docs/analysis.md#native-arrow-batches) | In-memory Arrow columns for Rust and Python |
| [`daxparse-editor`](docs/editor.md) | Caret context, local navigation, recovery explanations and verified edit proposals |
| [`daxparse-format`](docs/format.md) | Comment-preserving Rust formatter for retained documents, with checked output |
| [`dax-diagnostics`](crates/dax-diagnostics) | Internal source-build helper for shared Python and WASM diagnostic ranges and excerpts |
| [`dax-wasm`](packages/dax-wasm/README.md) | Typed browser/Node ESM, one-shot operations and reusable `DaxDocument` |
| [`dax-py`](crates/dax-py/README.md) | CPython 3.9+ stable-ABI wheel, scalar helpers, Arrow columns and PySpark examples |
| [`oracle`](oracle) | .NET 8 differential checks against the pinned [v1.0.1 contract](docs/v1.0.1-spec.md) |

Rust spans use UTF-8 bytes. Python and JavaScript expose UTF-16 units.
All edits address the original revision.

## Changes since v0.6.1

**v0.6.2 changes Rust package names, not parser behavior or Rust imports.**
Use `daxparse-core`, `daxparse-analysis`, `daxparse-format` and `daxparse-editor`
in Cargo instead of `dax-core`, `dax-analysis`, `dax-format` and `dax-editor`.
Keep importing `dax_core`, `dax_analysis`, `dax_format` and `dax_editor`.
Follow the [migration instructions](docs/releases.md#rust-package-migration)
to switch all dependencies together. Do not mix Git and registry copies.

Once v0.6.2 is on [GitHub Releases](https://github.com/savoy9/DaxParse-RS/releases),
[download and verify the bundle](docs/releases.md) with `tag=v0.6.2`.
The `dax-core-0.6.2.crate` download extracts to `daxparse-core-0.6.2/`.
For the CLI, WASM tarball and Python wheels, use the [v0.6.0 instructions](#install-v060)
with `0.6.2` in place of `0.6.0`. GitHub publication does not imply availability
on crates.io or PyPI.

## Changes since v0.6.0

**v0.6.1 is packaging only.** It improves the Python metadata and embedded
guide and adds separately approved PyPI publication for the same three
GitHub wheels. No parser, binding API or behavior changes. The v0.6.0
migration guidance below still applies.

For v0.6.1, use the [v0.6.0 instructions](#install-v060) with `0.6.1` in place of `0.6.0`.
**Only after PyPI promotion**, install in a virtual environment with
`python -m pip install "dax-parse==0.6.1"` or `uv pip install "dax-parse==0.6.1"`.
For Arrow columns use `dax-parse[arrow]==0.6.1` instead.
[Supported platforms and examples](crates/dax-py/README.md#install).

## Changes since v0.5.0

**Stricter dotted function names.** v0.5.0 accepted `F.2T()` and allowed
`F.2T` as a `DEFINE FUNCTION` target. In v0.6.0, digit-leading segments are valid
only in calls to `T.INV.2T` and `T.DIST.2T`, ignoring case. If you generate
custom functions, rename both the definition and its calls to use a name
such as `F.Probe`. [Compare queries across versions](docs/compatibility.md#dotted-names-after-v050).

**Masked Arrow display text.** Select [`masked_text`](docs/analysis.md#masked-display-text-arrow-only)
alone or with other fields in Rust `dax-arrow` or Python `analyze_arrow`.
It removes comments and replaces literals, including output labels:

```diff
- EVALUATE ROW("Count", -42, "Date", dt"2025-01-01") // private note
+ EVALUATE ROW(<string>, -<number>, <string>, <datetime>)
```

Null, empty and invalid inputs return null text. Unsupported syntax or
per-row limits yield null text with `fingerprint_error`, never a source fallback.
Arrow offset overflow rejects the batch. Other fields still refer to the
original parse. **Display only, not executable DAX or anonymization:**
identifiers, other fields and diagnostics can still
disclose sensitive data.

## Changes since v0.4.0

**v0.5.0** added [local formatting](docs/api.md#format-dax) for Python and
TypeScript (text or document) and [Rust](docs/format.md) (document).
Formatting preserves comments and validates the result without changing the
input. The CLI has no format command. Rust's [`Editor::explain_recovery`](docs/editor.md)
skips completion expectations when you only need a diagnostic explanation.

Calls can use `VAR.P`, `VAR.S`, axis pairs such as `ROWS COLUMNS` and
sort arguments such as `DESC BLANKS LAST`. A `DEFINE TABLE` with a visual
shape can precede another definition. See [upgrading from v0.4.0](docs/compatibility.md#upgrading-from-v040)
for dotted names and new Rust `NodeKind` variants.

## Changes since v0.3.0

**v0.4.0** added standalone CLI archives, native Rust Arrow batches and
[workload fingerprints](docs/analysis.md#structural-fingerprints) with
literal inspection and templates in Rust, Python and TypeScript.

## Changes since v0.2.0

Rust, Python and TypeScript now support revision-bound documents, typed syntax
and checked edits. The bindings include [diagnostic formatting](docs/api.md#diagnostic-details),
[local analysis](docs/analysis.md) and [editor assistance](docs/editor.md).
Python adds `analyze_arrow` for selected analysis fields. Rust users can add
`dax-analysis` and `dax-editor` from the same Git tag; the standalone archive
contains only `dax-core`. Both v0.2.0 fixes for `VAR` operands and column
variations are retained.

**Migration:** Query `DEFINE` now requires `T[Name]` for measures and columns,
a bare or single-quoted name for tables, and a bare or dotted name for functions.
Update exhaustive Rust `DiagCode` matches for `QualifiedDefinitionNameExpected`
(`DAXP1207`), `TableNameExpected` (`DAXP1208`) and `FunctionNameExpected`
(`DAXP1209`).

[Reference extraction](docs/analysis.md#identities-and-uses) now resolves
standalone quoted names to visible locals and binds `DEFINE VAR` names
throughout the query. These uses can change from `Table` to `Variable`;
Python table renames skip them and reject renames that would capture a local.
Duplicate `DEFINE VAR` names can leave `Reference::declaration` as `None`
even for a `Variable`. Reacquire live syntax views after document updates.

## Install v0.6.0

Use [GitHub Releases](https://github.com/savoy9/DaxParse-RS/releases)
for v0.6.0, not crates.io, npm or PyPI. Check that your tag and platform are listed.
The commands below target v0.6.0. For [v0.5.0](https://github.com/savoy9/DaxParse-RS/releases/tag/v0.5.0),
substitute `0.5.0` throughout; that version lacks `masked_text` and uses
the older dotted-name rules. In a fresh directory with GitHub CLI and GNU coreutils:

```sh
gh release download v0.6.0 --repo savoy9/DaxParse-RS
sha256sum --check SHA256SUMS
```

**CLI**: [choose one archive](docs/releases.md#standalone-cli) for Windows x64,
Linux x86-64 or Apple silicon macOS. The library packages do not install it.

**Rust** (edition 2024 toolchain): add the tagged dependency to `Cargo.toml`.

```toml
[dependencies]
dax-core = { git = "https://github.com/savoy9/DaxParse-RS.git", tag = "v0.6.0" }
```

Commit the consumer's `Cargo.lock` to pin the resolved commit and build with
`--locked`. Use the same Git tag for `dax-analysis`, `dax-editor`, `dax-format`
or `dax-arrow`. For core alone, you can instead extract `tar -xzf dax-core-0.6.0.crate`
beside `Cargo.toml` and use `dax-core = { path = "dax-core-0.6.0" }`.

**JavaScript / TypeScript** (Node 22 or browser ESM): install the tarball
in your project. It includes the WASM binary, loaders and type declarations.
Call `await init()` before parsing; see the [binding examples](packages/dax-wasm/README.md).

```sh
npm install ./daxparse-wasm-0.6.0.tgz
```

**Python** (standard CPython 3.9+): in a virtual environment, install
one wheel matching your system. For other platforms, see
the [platform policy and source build options](docs/releases.md).
Only column operations need PyArrow 16+. For versions separately published
to PyPI, see [pip and uv installation](crates/dax-py/README.md#install).

```sh
# Linux x86-64 (glibc 2.28+)
uv pip install ./dax_parse-0.6.0-cp39-abi3-manylinux_2_28_x86_64.whl
# macOS 11+ (Apple silicon)
uv pip install ./dax_parse-0.6.0-cp39-abi3-macosx_11_0_arm64.whl
# Windows x64
uv pip install ./dax_parse-0.6.0-cp39-abi3-win_amd64.whl
```

```python
import dax_parse as dax

doc = dax.Document("sum(Sales[Amount])", source_kind="Measure")
assert doc.format(known_functions=["SUM"]) == "SUM ( Sales[Amount] )"
assert doc.analysis().metrics()["calls"] == 1
```

## Measured results

These are local syntax benchmarks on a shared Ryzen 9 5950X running Ubuntu
24.04 under WSL (Rust 1.100.1, Node 22.24.0). They compare v0.1.0 with
the parser and bindings in v0.1.1 (commit `3a59ac7`, before version and
documentation changes), including each revision's build settings.

| Operation | v0.1.0 p50 | v0.1.1 p50 | Paired speedup |
|---|---:|---:|---:|
| Rust: parse six Quickstart inputs in rotation | 2.430 us | 0.860 us | 2.840x |
| Rust: parse a 100,060-byte query | 1,067.960 us | 381.803 us | 2.850x |
| Rust: parse, rename and update syntax (10k rows, per row) | 4.960 us | 0.945 us | 5.227x |
| Node: read local WASM and initialize | 28.850 ms | 3.891 ms | 7.226x |
| Node: warm document rewrite, built-in query | 20.530 us | 4.325 us | 4.717x |

Times are medians of run medians. Speedup is the median of **paired**
baseline/new time ratios (16 native pairs, 10 Node pairs), not the ratio
of the displayed medians. The rename baseline reparses from scratch.
Node initialization excludes import and process startup. The warm loop
includes update, validation, reference and node lookup, rename and render.
The browser payload grew from 128,298 to 156,104 bytes (53,454 to 61,498
gzip) for WASM and unminified browser JS combined. These are not browser
latencies or end-to-end application timings.

For the public workloads, run the [native drivers](#matched-release-benchmarks)
without a fixture directory and the [Node benchmark](packages/dax-wasm/README.md#build-and-measure)
with `SPACEPARTS_DIR` unset. Compare the same cases in separate checkouts
of each tag, alternating order on the same machine.

**Python: batch vs scalar, both on v0.1.1.** These are milliseconds per
100,000 strings using the installed Linux wheel, not a comparison to v0.1.0
or a Spark job. [`bench.py`](crates/dax-py/bench.py) cycles six expressions
and checks identical Arrow results. The scalar loop converts each input
to Python, calls the binding and builds a typed Arrow array. Run
`taskset -c 6 python bench.py` from `crates/dax-py` (choose an available
CPU). This run used CPython 3.13.18, PyArrow 26.0.1 and 21 alternating
batch/loop pairs with nearest-rank percentiles.

| Operation | Arrow batch p50 / p95 ms | Python loop p50 / p95 ms |
|---|---:|---:|
| Validate | 17.490 / 18.705 | 254.792 / 276.717 |
| Extract references | 62.198 / 68.321 | 604.078 / 684.313 |
| Strip comments | 16.385 / 26.225 | 128.338 / 148.268 |
| Rename and revalidate | 59.316 / 73.406 | 225.446 / 289.809 |

## Core

The [standalone WASM example](examples/downstream-wasm) is outside
the workspace and has its own lockfile. In this checkout it uses a relative
path to test the checked-out revision.
No parser edits or npm packages are needed. With Rust and Node 22:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version '=0.2.130' --locked --bin wasm-bindgen
sh examples/downstream-wasm/build.sh
node --test examples/downstream-wasm/smoke.cjs
```

To use the example outside this checkout, copy its directory,
replace the `dax-core` line with the git dependency above, and run `cargo build`
once there to update its lockfile before running the locked build.

`lex(source, LexOptions::default())` returns a `ParseArena` including EOF.
`lex_into(source, options, &mut arena)` clears previous results and reuses
capacity without allocating when the buffers are large enough. Keep the
original source for `token.span.text(source)` and `token.value_text(source)`;
the latter borrows unless it must unescape doubled delimiters. Spans are
UTF-8 bytes; `max_candidate_len` counts UTF-16 units, including delimiters.

```rust
use dax_core::{ParseArena, ParseOptions, SourceKind, parse_into};

let mut tree = ParseArena::default();
let source = "EVALUATE {1, 2}";
let options = ParseOptions { source_kind: SourceKind::Query, ..Default::default() };
let root = parse_into(source, options, &mut tree);
assert!(tree.diagnostics().next().is_none());
assert_eq!(tree.to_full_string(root, source), source);
```

`parse` creates a fresh arena; `parse_into` retains scratch buffers and
invalidates old IDs. `root()` returns the compilation unit. Use `children`
and the iterative `descendant_*` iterators rather than storage order. Pass
`true` to descend into skipped-token trivia. `find_token` and `find_node`
take byte offsets/spans. `next_token` and `prev_token` stay within the same
tree or skipped run and optionally include zero-width tokens. `trimmed_span`
excludes exterior trivia. `doc_comment` decodes attached `///` blocks lazily.
`write_full_text(node, source, &mut output)` appends the same lossless text as
`to_full_string` to a reusable `String`. Traversal keeps up to 64 pending
sibling lists inline and spills deeper walks to the heap.
Syntax facts are methods on `TokenKind` and `TriviaKind`; `quote_table_name`,
`quote_bracketed_name` and `quote_string_literal` escape DAX delimiters.

For syntax checks, `validate_into(source, options, &mut tree)` reuses the
same arena and produces the same ordered diagnostics as `parse_into` without
building a CST. Previous IDs are invalidated; only `tree.diagnostics()` is
populated, not diagnostic owners, nodes, tokens or trivia.

**Source-only reference extraction** uses the same grammar.
Create `let mut refs = ReducedReferences::default()` and call
`refs.extract(source, options, &mut arena)` to reuse the reference buffer
and a complete non-trivia token buffer without building a CST.
Keep `refs` alive while iterating `(Reference, TextSpan)`
pairs. The span is trimmed and preserves the original spelling. Names borrow
the source or reusable decoded text. Node and declaration IDs match a full
parse of the identical source and options, but the diagnostics arena cannot
resolve them. Use `parse_into` directly when navigation is required.

For allocation-free direct views, use `tree.expression(root)` on an expression
compilation unit, `tree.callee(call)` and `tree.arguments(call)` for present
expressions. `tree.argument_slots(call)` retains omitted positions as `None`;
`tree.delimiters(call)` gives the open and close token spans, including
zero-width missing tokens. `declarations` and `declaration` expose names and
initializers; `return_expression` unwraps a VAR block. `order_by_items` and
`order_by_item` expose expression and optional direction separately from trivia.
`tree.variation(id)` splits `Table[Column].[Name]` into the qualified column
and bracketed variation name. Only the base column appears in references.
Query `DEFINE` requires table-qualified `MEASURE` and `COLUMN` names
such as `'Sales'[Revenue]`. Query target checks, variation suffixes and
unparenthesized `VAR` operands are
[extensions to the pinned grammar](docs/v1.0.1-spec.md#rust-grammar-extensions).
`DiagCode::default_message()` returns static English text, without formatting.

Workspace tests require a Python with development libraries for PyO3. Set
`PYO3_PYTHON` to that interpreter if it is not the default (e.g. the
[uv environment](crates/dax-py/README.md)). Core-only tests need no Python.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo check -p daxparse-core --target wasm32-unknown-unknown
```

## Rewriting and editor positions

```rust
use dax_core::{parse, apply_edits, TextEdit, LineIndex};

let source = " /* keep */ SUM([Sales])";
let tree = parse(source, Default::default());
let field = tree.references(source).find(|r| r.name == "Sales").unwrap();
let edit = TextEdit::node(&tree, field.node, "[Net]");
assert_eq!(apply_edits(source, &[edit]).unwrap(), " /* keep */ SUM([Net])");
assert_eq!(LineIndex::new(source).position(edit.span.start), Some((1, 17)));
```

Edits always address the original source. `TextEdit::node` trims exterior
trivia, `TextEdit::token` targets token text only. `apply_edits_into` reuses
a `String` and does not sort or allocate scratch for ordered edits. Insertions
precede replacements at the same byte and preserve input order. Invalid bounds,
split characters and overlaps fail without modifying the output.

`apply_edits_and_parse_into(source, edits, options, &mut tree, &mut out)`
also updates the tree. Supply the unmodified parse of `source`; on success
the new IDs and spans refer to `out`. Clean, localized edits can reuse
unchanged tokens. With unchanged options, a single bracketed-name rename
can retain tree structure. On native targets only, literal edits can also
retain structure, a whole argument replacement can reparse just
that expression, and two insertions wrapping an argument, expression root
or EVALUATE expression in a call can retain its subtree. Uncertain boundaries
or nesting fall back to rebuilding syntax or parsing from scratch. Invalid
edits leave both buffers unchanged.

`apply_edits_in_span(source, span, edits, BoundaryOwnership::Start)` renders
just the selected bytes, including insertions at the start but not at the end.
Use `End`, `Both` or `Neither` for other ownership policies. An empty span
includes insertions once if either edge is owned. A replacement beginning at
the end is outside, even when a closing insertion there is included. All spans
must be valid; crossing an edge or conflicting inside fails. The `_into`
variant also reuses output storage for ordered edits.

For nested changes, `PatchMap::set(id, SpanMode::Trimmed, Patch::Wrap("(", ")"))`
accepts either node or token IDs. `Full` includes exterior trivia. The last
patch per ID wins. Replace/delete suppress descendants but not patches on
exterior skipped trivia. Wrappers nest in tree order; missing leaves outside
a trim are inserted at its nearest edge. Crossing spans are errors.
`render_into` indexes patches and
trimmed edges in linear time, then uses an explicit stack and one output
splice. Only use IDs, source and tree from the same parse.

`references` skips definition targets and yields decoded names in source
order. Without a model, `T[X]` is a column candidate with qualifier `T`,
`[X]` a measure candidate, and a bare name a table unless bound by `VAR` or
a lambda. `Reference::declaration` identifies the declaring VAR or lambda
parameter for an unambiguous variable use and is `None` otherwise. Ordinary
VARs become visible after their initializer; `DEFINE VAR` names are visible
throughout the query. `@p` is an external parameter.
`references_into(root, source, &mut out)` reuses a result vector, resolving
only declarations inside the supplied subtree. For `T[X].[Date]`, start
at the variation or its base, not the suffix: as in v0.2.0, starting this
low-level walk directly at `[Date]` misclassifies it as a measure.
`preceding_comments` includes comments after
introducers such as `,` and `=`; filter their spans for directive markers.
`without_comments` removes comment trivia, not string contents, and does not
insert whitespace: adjacent tokens can fuse.

`Utf16Mapper` maps zero-based byte offsets to/from UTF-16 units. ASCII needs
no allocation; otherwise two `u32` endpoints per non-ASCII scalar support
binary searches. `LineIndex` adds one-based lines and UTF-16 columns for
all DAX line endings. Invalid offsets and split surrogate pairs return `None`.

## Oracle

From the repository root, use Git, a .NET SDK with .NET 8 targeting support,
and the .NET 8 runtime. Setup downloads the pinned MIT reference; only the
fixture collector uses xUnit. On Unix use `sh oracle/setup-oracle.sh`.

```powershell
.\oracle\setup-oracle.ps1
dotnet build .\oracle\dax-oracle
.\oracle\verify.ps1  # PowerShell 7: regenerate, compare, and replay every fixture
'{"id":"example","source":"SUM([Sales])"}' | dotnet run --no-build --project .\oracle\dax-oracle -- eval
dotnet run --no-build --project .\oracle\dax-oracle -- eval --input fixtures\cases.jsonl --output oracle\dax-oracle\obj\cases.out
dotnet run --no-build --project .\oracle\dax-oracle -- export-corpus --out fixtures
```

The JSONL fixtures contain replayable requests, not cached answers. Replay `bmp.jsonl`
and `stress.jsonl` the same way as `cases.jsonl`. A failed round trip returns
a nonzero exit code. The oracle's UTF-16 offsets are **not** Rust byte indices.

`export-diagnostics --out fixtures` regenerates the shared tab-separated
[message catalog](fixtures/messages.tsv) and [recovery cases](fixtures/diagnostics.tsv).
Join each ordered `code:start:length` entry to the catalog by code. All 44
v1.0.1 defaults are literal: the oracle triggers the eight lexer diagnostics
and calls `DaxParserDiagnosticCodes` for all parser defaults, even reserved
codes not emitted in normal parses. `verify.ps1` checks both files.
The Rust and binding catalogs append three query target errors (DAXP1207-1209).

## Lexer and parser parity

After building the oracle, generate a fresh binary stream (the output must
not already exist). Run Cargo from the same checkout, including under WSL:

```powershell
dotnet run --no-build --project .\oracle\dax-oracle -- lex-stream --fixtures fixtures --output oracle\dax-oracle\obj\lex.bin
dotnet run --no-build --project .\oracle\dax-oracle -- parse-stream --fixtures fixtures --output oracle\dax-oracle\obj\parse.bin
```

```sh
cargo run --release -p lex-parity -- oracle/dax-oracle/obj/lex.bin
cargo run --release -p lex-parity -- oracle/dax-oracle/obj/parse.bin
```

The runner checks token and trivia fields, decoded values, lexical diagnostics,
UTF-16 spans and lossless byte tiling for 66,981 fixtures, 41,811 representable
fuzz inputs and two supplementary-character limit cases. Parser replay compares
canonical trees, ordered diagnostics and reconstruction for the same fixtures,
14,052 representable parser fuzz inputs and three depth/lexer-limit cases.
The [25 parser exceptions](docs/v1.0.1-spec.md#reproducible-fuzz-streams)
cover 19 VAR operands and six DEFINE queries. The 23 seeded dotted names
match v1.0.1 directly; replay also checks each modified identifier control
against its own v1.0.1 snapshot.
Both streams also check `validate_into` against `parse_into` for exact byte
spans, codes, severities and diagnostic order.
Delete both generated `.bin` files after replay. `cargo test --workspace`
checks warmed allocations and small-stack navigation without the oracle.

## Matched Release benchmarks

After oracle setup, run from the repository root on the same machine and OS:

```sh
dotnet run -c Release --project tools/bench/Bench.csproj
cargo run --locked --release -p dax-bench
```

Optionally append `-- "$fixture_dir"` to both commands for SpaceParts. The C#
driver first extracts the six pinned Quickstart inputs (LF) and generates a
100,060-byte DEFINE/EVALUATE query under ignored `tools/bench/obj/inputs`.
Both programs read the six external ASCII `.dax` files directly if supplied.
No model, fixture contents or query results are exported.

Compare the CSV `case`, `bytes/row`, `rows` and `check` fields before comparing
timings. Each timed operation validates parser diagnostics. Parse-only and
parse + lossless reconstruction are separate. SpaceParts walks all descendant
nodes, wraps the EVALUATE expression in `CALCULATETABLE(...)` via two insertions,
then updates the syntax and validates. This measures syntax work, not the downstream
interaction engine. The 10,000-row loop cycles the four Quickstart expressions,
renames the first bracketed token and updates syntax using one arena and output buffer
in Rust. There is no Spark runtime or transport in these timings.

Each case warms up for 1,200 rows (12 for the large query), excluding file
I/O and setup. Throughput is decimal input MB/s; p50 and p95 use nearest-rank
per-row microseconds. Allocation bytes are per-thread managed allocations
in .NET and allocator requests in Rust, not live memory. `arena_B/char` is
separate: fresh Rust arena size plus net retained heap capacity, including
parser scratch, summed over inputs and divided by total input characters.
