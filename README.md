# DaxParse-RS
AI Port of [tenfingerseddy/dax-parser](https://github.com/tenfingerseddy/dax-parser) to Rust.

Lossless DAX syntax, diagnostics, reference extraction and source rewriting.
This workspace does not evaluate DAX or bind names to a semantic model.

| Module | Use |
|---|---|
| [`dax-core`](crates/dax-core) | Dependency-free `no_std` + `alloc` Rust lexer, CST parser, navigation, span patches and editor positions |
| [`dax-wasm`](packages/dax-wasm/README.md) | Typed browser/Node ESM, one-shot operations and reusable `DaxDocument` |
| [`dax-py`](crates/dax-py/README.md) | CPython 3.9+ stable-ABI wheel, scalar helpers, Arrow columns and PySpark examples |
| [`oracle`](oracle) | .NET 8 differential checks against the pinned [v1.0.1 contract](docs/v1.0.1-spec.md) |

Rust spans use UTF-8 bytes. Python and JavaScript expose UTF-16 units.
All edits address the original revision.

## Measured results

Local Release measurements on WSL Ubuntu 24.04 (Ryzen 9 5950X, CPU 6).
They describe syntax work, not end-to-end UI or Spark jobs.

- Native Rust: 216,221 rows/s on the 10k-row rewrite loop with no warmed
  allocations. Worst p95 across the six SpaceParts queries was 32.4 us.
- WASM + browser JS: 126,816 bytes raw, 52,767 gzip, 45,247 Brotli.
  Node 22.24.0 measured 30.0 ms median cold compilation/instantiation
  and 0.237 ms worst SpaceParts p95 in the [binding benchmark](packages/dax-wasm/README.md).
- Python: the installed wheel processed 100k rows **2.54–6.43x faster**
  than a Python loop with the same Arrow inputs and typed results.

| 100k strings | Rows/s | Input MB/s | Arrow p50 / p95 ms | Python loop p50 / p95 ms |
|---|---:|---:|---:|---:|
| Validate | 1,957,842 | 62.65 | 51.077 / 53.029 | 292.212 / 311.223 |
| Extract references | 1,129,202 | 36.13 | 88.558 / 92.752 | 569.140 / 603.586 |
| Strip comments | 4,026,526 | 128.85 | 24.835 / 26.396 | 113.868 / 120.700 |
| Rename and revalidate | 800,641 | 25.62 | 124.900 / 128.739 | 316.786 / 328.891 |

[`bench.py`](crates/dax-py/bench.py) cycles six short expressions on CPython
3.13.18 / PyArrow 26.0.1. It compares outputs before timing 21 alternating
batch/loop pairs at 10k and 100k rows. The loop converts each Arrow scalar
to Python, calls the scalar binding and builds a matching Arrow result.
Rates use median batch time and decimal input MB; p95 uses nearest rank.

## Core

For a downstream Cargo project, once the `v0.1.1` tag is published, use:

```toml
[dependencies]
dax-core = { git = "https://github.com/savoy9/DaxParse-RS.git", tag = "v0.1.1" }
```

Commit the consumer's `Cargo.lock` to pin the resolved commit and build with
`--locked`. The [standalone WASM example](examples/downstream-wasm) is outside
the workspace and has its own lockfile. In this checkout it uses a relative
path to test the exact revision under development, including before tagging.
No parser edits or npm packages are needed. With Rust and Node 22:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version '=0.2.130' --locked --bin wasm-bindgen
sh examples/downstream-wasm/build.sh
node --test examples/downstream-wasm/smoke.cjs
```

To use the example outside this checkout after release, copy its directory,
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
`DiagCode::default_message()` returns static English text, without formatting.

Workspace tests require a Python with development libraries for PyO3. Set
`PYO3_PYTHON` to that interpreter if it is not the default (e.g. the
[uv environment](crates/dax-py/README.md)). Core-only tests need no Python.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo check -p dax-core --target wasm32-unknown-unknown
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
a lambda. `Reference::declaration` is the exact declaring VAR or lambda parameter
node for variable uses and `None` otherwise. An initializer sees the previous
binding before its declaration takes effect. `@p` is an external parameter.
`references_into(root, source, &mut out)` reuses a result vector, resolving
only declarations inside the supplied subtree.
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
Both streams also check `validate_into` against `parse_into` for exact byte
spans, codes, severities and diagnostic order.
Delete both generated `.bin` files after replay. `cargo test --workspace`
checks warmed allocations and small-stack navigation without the oracle.

## Matched Release benchmarks

After oracle setup, run from the repository root on the same machine and OS:

```sh
dotnet run -c Release --project tools/bench/Bench.csproj -- "$fixture_dir"
cargo run --release -p dax-bench -- "$fixture_dir"
```

Omit the directory argument on both commands to skip SpaceParts. The C#
driver first extracts the six pinned Quickstart inputs (LF) and generates a
100,060-byte DEFINE/EVALUATE query under ignored `tools/bench/obj/inputs`.
Both programs read the six external ASCII `.dax` files directly if supplied.
No model, fixture contents or query results are exported.

Compare the CSV `case`, `bytes/row`, `rows` and `check` fields before comparing
timings. Each timed operation validates parser diagnostics. Parse-only and
parse + lossless reconstruction are separate. SpaceParts walks all descendant
nodes, wraps the EVALUATE expression in `CALCULATETABLE(...)` via two insertions,
then reparses and validates. This measures syntax work, not the downstream
interaction engine. The 10,000-row loop cycles the four Quickstart expressions,
renames the first bracketed token and reparses using one arena and output buffer
in Rust. There is no Spark runtime or transport in these timings.

Each case warms up for 1,200 rows (12 for the large query), excluding file
I/O and setup. Throughput is decimal input MB/s; p50 and p95 use nearest-rank
per-row microseconds. Allocation bytes are per-thread managed allocations
in .NET and allocator requests in Rust, not live memory. `arena_B/char` is
separate: fresh Rust arena size plus net retained heap capacity, including
parser scratch, summed over inputs and divided by total input characters.
