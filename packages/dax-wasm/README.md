# @daxparse/wasm

Install the prebuilt package directly from GitHub Releases:

```sh
npm install https://github.com/savoy9/DaxParse-RS/releases/download/v0.2.0/daxparse-wasm-0.2.0.tgz
```

Typed ESM for Node and browsers. Call `await init()` once. Node reads the
bundled WASM file; browsers fetch it relative to the module. For a separate
asset pipeline, `@daxparse/wasm/wasm` exports the binary and `init(bytes)`
accepts a `Uint8Array` or `ArrayBuffer`. With Vite, exclude `@daxparse/wasm`
from dependency prebundling to retain relative asset URLs, or import the
binary with `?url` and supply bytes explicitly.

```ts
import { init, DaxDocument, quoteBracketedName } from '@daxparse/wasm';

await init();
const doc = new DaxDocument('EVALUATE ROW("Total", /* keep */ [Sales])',
                            { sourceKind: 'Query' });
try {
    const field = doc.references().find(r => r.kind === 'Measure');
    if (field) doc.applyEdits([{ ...field, replacement: quoteBracketedName('Net') }]);
    console.log(doc.render(), doc.diagnostics());
} finally {
    doc.free();
}
```

For one-shot calls use `parse` (validity and diagnostics), `validate`,
`references`, `lex` (tokens including EOF and lexer diagnostics), `syntaxFacts`
(first token), `stripComments`, `quoteTableName`, `quoteBracketedName`,
`quoteStringLiteral` or `applyEdits`. Parse options default to
`{ sourceKind: 'Expression', allowLeadingEquals: false, maxDepth: 256 }`.
Depth is limited to 0–256. References are syntactic, not model bindings.
Comment removal does not add whitespace and throws on terminal lexer limits
(`DAXL1007`/`DAXL1008`) rather than returning a partially stripped buffer.
Identifier quoting rejects line breaks; string literals allow them.

`update(source)` and `applyEdits(edits)` reuse the same arena. `applyEdits`
can reuse unchanged tokens and, for a single bracketed-name rename, the
tree structure. Both have the same result as a fresh parse; use
`valid()` or `diagnostics()` on the new revision. Syntax errors are data.
`render()` caches the current string after successful updates and single
edits. After a batch it reads the result from Rust on the next render.
All spans are zero-based UTF-16 `{ start, length }` in the original revision;
diagnostic lines and UTF-16 columns start at 1. Overlaps, invalid offsets
and split surrogate pairs throw `RangeError` without changing the document.
Coincident insertions keep input order. Lone surrogates throw `TypeError`
rather than being silently replaced. `nodeAtUtf16(offset)` returns the
token's parent, with trimmed and full spans; `syntaxFacts(offset)` describes
the token. EOF is addressable. `precedingDirective(offset, marker = "@")`
returns the last attached comment containing the marker, or `undefined`.
Structured reads decode packed records directly from WASM memory. The
wrapper consumes the temporary view synchronously; results are detached
snapshots and remain valid after edits, other reads or disposal.
`free()` is idempotent; dispose of each
document when its buffer closes. TypeScript 5.2+ callers can also use
`using doc = new DaxDocument(...)` on runtimes with `Symbol.dispose`.

## Build and measure

From this directory, with a POSIX shell, Rust and Node 22:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version '=0.2.130' --locked --bin wasm-bindgen
npm ci
npm run build
npm test
npm run bench
```

The `wasm-release` profile optimizes `dax-core` for speed (level 2) and
the rest for size (`z`). The build generates web glue in `pkg/`, runs
Binaryen `wasm-opt -O3 --converge` with similar-function merging and limited
single-caller inlining when available, and compiles the typed
wrapper and declarations into `dist/`. No SIMD runtime support is required.
The one-shot `parse` and `validate` APIs share the document parser to keep
one grammar in the bundle; both temporarily construct a syntax tree.
`npm pack` builds the local package. No runtime npm dependencies are required.

Tests and benchmarks use only the built-in query by default. Set
`SPACEPARTS_DIR` to a directory containing `.dax` files to load additional
queries read-only. The browser total
sums unminified ESM and WASM, each compressed separately (gzip 9 and Brotli
11); Node adds its own loader. Cold timings use 15 fresh Node processes per
mode, excluding process startup. Compile + instantiate starts with bytes in
memory; the other timings include local file I/O. Each warmed sample updates
one retained document, validates, extracts references, inspects a node,
replaces the first measure or column by span, reparses, validates and renders.
Each query gets 1,200 warmups and 5,000 samples (nearest-rank p50/p95).
The reported .NET 9 figures are historical context, not a matched rerun.
