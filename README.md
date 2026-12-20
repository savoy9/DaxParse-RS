# DaxParse-RS

Rust foundations for a lossless DAX lexer, CST parser and span-patch engine,
with WASM and PySpark bindings planned. `dax-core` provides a dependency-free
`no_std` + `alloc` lexer and lossless CST parser, checked against the
[v1.0.1 contract](docs/v1.0.1-spec.md) by a .NET 8 oracle.

## Core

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
Syntax facts are methods on `TokenKind` and `TriviaKind`; `quote_table_name`,
`quote_bracketed_name` and `quote_string_literal` escape DAX delimiters.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo check -p dax-core --target wasm32-unknown-unknown
```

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

`fixtures` contains replayable requests, not cached answers. Replay `bmp.jsonl`
and `stress.jsonl` the same way as `cases.jsonl`. A failed round trip returns
a nonzero exit code. The oracle's UTF-16 offsets are **not** Rust byte indices.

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
Delete both generated `.bin` files after replay. `cargo test --workspace`
checks warmed allocations and small-stack navigation without the oracle.
