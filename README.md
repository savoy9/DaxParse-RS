# DaxParse-RS

Rust foundations for a lossless DAX lexer, CST parser and span-patch engine,
with WASM and PySpark bindings planned. `dax-core` provides a dependency-free
`no_std` + `alloc` lexer and flat arena, checked against the
[v1.0.1 contract](docs/v1.0.1-spec.md) by a .NET 8 oracle. The Rust parser
is not implemented yet.

## Core

`lex(source, LexOptions::default())` returns a `ParseArena` including EOF.
`lex_into(source, options, &mut arena)` clears previous results and reuses
capacity without allocating when the buffers are large enough. Keep the
original source for `token.span.text(source)` and `token.value_text(source)`;
the latter borrows unless it must unescape doubled delimiters. Spans are
UTF-8 bytes; `max_candidate_len` counts UTF-16 units, including delimiters.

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

## Lexer parity

After building the oracle, generate a fresh binary stream (the output must
not already exist). Run Cargo from the same checkout, including under WSL:

```powershell
dotnet run --no-build --project .\oracle\dax-oracle -- lex-stream --fixtures fixtures --output oracle\dax-oracle\obj\lex.bin
```

```sh
cargo run --release -p lex-parity -- oracle/dax-oracle/obj/lex.bin
```

The runner checks token and trivia fields, decoded values, lexical diagnostics,
UTF-16 spans and lossless byte tiling for 66,981 fixtures, 41,811 representable
fuzz inputs and two supplementary-character limit cases. Delete the generated
`lex.bin` after replay. `cargo test --workspace` also checks warmed allocations
without requiring the oracle.
