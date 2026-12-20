# DaxParse-RS

Rust foundations for a lossless DAX lexer, CST parser and span-patch engine,
with WASM and PySpark bindings planned. Phase 1 provides the dependency-free
`no_std` + `alloc` arena, the [v1.0.1 contract](docs/v1.0.1-spec.md), and a
.NET 8 differential oracle. The Rust lexer and parser are not implemented yet.

## Core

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
