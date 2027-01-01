# @daxparse/wasm

Parse, format, analyze and edit DAX locally in Node.js or the browser.
The package includes ESM, TypeScript declarations and a prebuilt WebAssembly
binary. No Rust toolchain or runtime npm dependencies are required.

## Install

This project distributes `@daxparse/wasm` through
[GitHub Releases](https://github.com/savoy9/DaxParse-RS/releases), **not the npm registry**.
From your project, download the tarball with the GitHub CLI, then install
the local file. Match the tag and tarball versions (shown for v0.6.0):

```sh
gh release download v0.6.0 --repo savoy9/DaxParse-RS --pattern daxparse-wasm-0.6.0.tgz
npm install --ignore-scripts ./daxparse-wasm-0.6.0.tgz
```

See the [release guide](https://github.com/savoy9/DaxParse-RS/blob/main/docs/releases.md)
for checksum verification.

## Use in Node.js and browsers

Call `await init()` once. Node reads the bundled WASM file; browsers fetch
it relative to the module. For a separate asset pipeline,
`@daxparse/wasm/wasm` exports the binary and `init(bytes)`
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

For [local formatting](https://github.com/savoy9/DaxParse-RS/blob/main/docs/api.md#format-dax), import `format` for
one-shot text or call `doc.format()` on a retained document. Neither edits the input.

For [local analysis](https://github.com/savoy9/DaxParse-RS/blob/main/docs/analysis.md), use
`doc.analysis()` and select `metrics()`, `occurrences()` or `graph()`.
`release()` drops the shared analysis indexes without freeing `doc`.
Use `doc.analysis()?.fingerprints(['l2'])` for
[workload grouping](https://github.com/savoy9/DaxParse-RS/blob/main/docs/analysis.md#fingerprints-in-python-typescript-and-arrow).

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
wrapper consumes the temporary view synchronously. Records from `references()`,
`diagnostics()` and `nodeAtUtf16()` are detached snapshots. Reacquire live
[syntax views](https://github.com/savoy9/DaxParse-RS/blob/main/docs/documents.md), cursors and analysis after an edit.
`free()` is idempotent; dispose of each
document when its buffer closes. TypeScript 5.2+ callers can also use
`using doc = new DaxDocument(...)` on runtimes with `Symbol.dispose`.

## Diagnostic details

`formatDiagnostics` adds the parser's English messages and exclusive end
positions to `parse`, `lex` or `doc.diagnostics()` results. Pass the **same
source revision** (for a document, `doc.render()`). No parsing, grouping or
editing occurs. `diagnosticCatalog()` returns a fresh array of all 47
`{ code, severity, message }` defaults after `init()`.

```ts
import { init, parse, formatDiagnostics } from '@daxparse/wasm';

await init();
const source = 'VAR Revenue = SUM(Sales[Amount])\r\nDIVIDE(Revenue, [Orders])';
const raw = parse(source).diagnostics;
const details = formatDiagnostics(source, raw, { includeExcerpt: true });
console.log(details.find(d => d.code === 'DAXP1080')?.message);
// RETURN expected after the variable declarations.
```

`line`, `column`, `endLine` and `endColumn` are one-based; CRLF is one
break. Columns, offsets and lengths count UTF-16 units. `excerpt` is `null`
by default. When enabled, `excerpt.start` is absolute and the zero-based
`excerpt.highlight` span is relative to `excerpt.text`. A zero-length
highlight is an insertion point, including at EOF. The unmodified excerpt
can span lines and includes up to 40 units before the start and 120 from
the start (at most 40 after the end), without splitting a surrogate pair.
Only the highlight is clipped; `start` and `length` always cover the full
diagnostic. Invalid spans or unknown code/severity pairs throw `RangeError`.

## Build and measure

From [packages/dax-wasm in a source checkout](https://github.com/savoy9/DaxParse-RS/tree/main/packages/dax-wasm),
with a POSIX shell, Rust and Node 22:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version '=0.2.130' --locked --bin wasm-bindgen
npm ci
npm run build
node --test test/*.test.js
npm run bench
```

The `wasm-release` profile optimizes `dax-core` for speed (level 2) and
the rest for size (`z`). The build generates web glue in `pkg/`, runs
Binaryen `wasm-opt -O3 --converge` with similar-function merging and limited
single-caller inlining when available, and compiles the typed
wrapper and declarations into `dist/`. No SIMD runtime support is required.
The one-shot `parse` and `validate` APIs share the document parser to keep
one grammar in the bundle; both temporarily construct a syntax tree.
`npm pack` builds the local package. The
[release smoke test](https://github.com/savoy9/DaxParse-RS/blob/main/tools/release/smoke.sh)
installs the tarball outside the checkout, runs it in Node and Chrome, and
type-checks the formatting example against the installed declarations.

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
