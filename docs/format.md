# Format retained DAX

[Python and TypeScript examples](api.md#format-dax)
use this same formatter in the wheel and WASM package.

Use `daxparse-format` and `daxparse-core` from the [same source](releases.md#rust-package-migration). Both use `no_std` +
`alloc`. The formatter is a separate dependency, not a parser feature.

```rust
use dax_core::{Document, ParseOptions, SourceKind};
use dax_format::{format, FormatOptions};

let doc = Document::parse(
    "var x=sum(T[C]) return x+1".into(),
    ParseOptions { source_kind: SourceKind::Measure, ..Default::default() },
).unwrap();
let text = format(&doc, FormatOptions::default(), &["SUM"]).unwrap();
assert_eq!(text, "VAR x = SUM ( T[C] )\nRETURN\n    x + 1");
```

An editor can pass its current document without invalidating any views. A
batch caller can parse each source once, then format or report diagnostics.
For embedded DAX, pass only the DAX and reapply host indentation afterwards.
The same call handles [all source kinds](compatibility.md#source-kinds).

| `FormatOptions` field | Default | Example |
|---|---|---|
| `line_width` | `100` Unicode scalars | At `10`, `f(1,2)` fits as `f ( 1, 2 )`; at `9` it wraps. |
| `compact_parentheses` | `false` | `true` gives `SUM(x)` instead of `SUM ( x )`. |
| `leading_commas` | `false` | `true` starts continuation lines with the separator instead of ending the preceding line with it. |

Width is a layout target, not a limit on indivisible tokens, comments or pairs.
For example, `ROW("A",1,"B",2)` with both switches on becomes:

```dax
ROW(
    "A", 1
    , "B", 2
)
```

## Style

- Indent four spaces per level, never align under a name. Calls that fit
  stay flat. Otherwise put each argument on a new line and align the closing
  delimiter with the opening line's indentation.
- Keep `SWITCH` conditions with results and output names with expressions
  in `ROW`, `ADDCOLUMNS`, `SELECTCOLUMNS`, `SUMMARIZE`, `SUMMARIZECOLUMNS`
  and `GROUPBY`. Two such pairs force a break even if they fit. A long
  nested call breaks inside the pair. Keep `TOPN`, `RANKX` and `CONCATENATEX`
  order expressions with their direction, including the intervening `RANKX`
  value slot.
- Keep `VAR` assignments flat if they fit and don't nest calls. Otherwise
  indent the value below `=`. Put the result below `RETURN`. Break long
  binary chains before every operator of the same precedence, indented once.
- Start `DEFINE`, each definition, `EVALUATE`, `ORDER BY` and `START AT` on
  new lines. Ignore arbitrary wrapping; keep one blank line between
  definitions, variables or comments where there was one or more.
- Uppercase keywords. Pass `&[]` to keep call spellings, or supply preferred
  names like `&["SUM", "My.Library"]`. Matching ignores ASCII case and
  includes every dotted segment. The last supplied match wins. A `DEFINE
  FUNCTION` shadows a match throughout the query, preserving each occurrence's
  spelling. No model lookup, quote changes, qualification or other rewrites.
- Use the first line ending outside literals and comments (falling back to
  the first embedded break, then LF) and retain the presence of a final
  newline. Keep comment order, own-line and trailing placement, and
  block interiors. Trim trailing whitespace on line comments. A separator
  may change sides to keep a trailing comment with its code. For example,
  `F(1, // first` followed by `2)` becomes:

```dax
F (
    1, // first
    2
)
```

`FormatError::Syntax` carries the original diagnostics with Rust byte spans;
warnings and unknown names are allowed. Layout uses the retained tree, then
reparses **only the output** with the original options. Syntax errors (including
parser limits), changed tokens beyond planned casing, or changed comments
or non-comma anchors produce `FormatError::Validation`, never partial text.

[Shared JSONL examples](../fixtures/format.jsonl) use `source_kind`, `source`,
optional `allow_leading_equals`, the three optional fields above and optional
`known_functions`. `expected` is the exact string or `null` for refusal.
`cargo test --locked --release -p daxparse-format` also checks repeated formatting
at widths 24 and 100 with both switches in every combination on the existing
cases, stress, BMP and fingerprint JSONL sources.

## WebAssembly size

On Windows x64 with Rust 1.100.1 and Node 22.24.0, `npm ci`, `npm run build`
and `node bench.js` in `packages/dax-wasm` measured the following bytes
before (Rust-only formatter, `9e65573`) and after linking the bindings.
Both builds used `wasm-release`, wasm-bindgen 0.2.130 and Binaryen 132.

| Asset | Before | After | Added |
|---|---:|---:|---:|
| Optimized WASM | 325,195 | 349,780 | 24,585 |
| WASM, gzip level 9 | 133,195 | 143,237 | 10,042 |
| WASM, Brotli | 108,864 | 117,130 | 8,266 |
| Browser total including JS, gzip level 9 | 149,249 | 160,076 | 10,827 |

Parser-only users of this package also download the extra ~7% compressed.
Keeping one module lets the formatter borrow the existing arena and indexed
source directly. A separate instance would require transferring the tree or
parsing the source again. No formatting runs or allocates during parsing,
and Rust parser-only users still need no formatter dependency.

## Cost baseline

Run `cargo run --locked --release -p dax-bench --example format`. Windows
x64, Rust 1.100.1, default style, median of 21 warm runs per row. Includes
validation and dropping the result; excludes the retained input. Allocated
bytes count cumulative heap requests including buffer growth (an upper bound
on additional live heap, **not** peak RSS).

| Shape | Count | Input bytes | Output bytes | Median ms | Allocated bytes |
|---|---:|---:|---:|---:|---:|
| Literal list | 1,024 | 2,049 | 7,170 | 0.565 | 724,655 |
| Literal list | 4,096 | 8,193 | 28,674 | 1.924 | 2,896,955 |
| Literal list | 16,384 | 32,769 | 114,690 | 7.508 | 11,585,711 |
| Literal list | 65,536 | 131,073 | 458,754 | 30.257 | 49,323,847 |
| Addition chain | 1,024 | 2,047 | 8,185 | 0.603 | 585,589 |
| Addition chain | 65,536 | 131,071 | 524,281 | 31.199 | 38,837,913 |
| Single spine (depth) | 32 | 97 | 4,289 | 0.053 | 51,111 |
| Single spine (depth) | 64 | 193 | 16,769 | 0.130 | 164,895 |
| Single spine (depth) | 128 | 385 | 66,305 | 0.322 | 542,367 |
| Single spine (depth) | 256 | 769 | 263,681 | 0.930 | 1,512,951 |
| Depth-256 call trees | 1 | 769 | 263,681 | 0.952 | 1,512,951 |
| Depth-256 call trees | 2 | 1,539 | 529,417 | 1.696 | 2,436,981 |
| Depth-256 call trees | 4 | 3,079 | 1,060,889 | 3.295 | 4,285,041 |
| Depth-256 call trees | 8 | 6,159 | 2,123,833 | 6.386 | 7,981,161 |

Flat widths are computed once in arena order. An explicit stack avoids
recursion on long chains. Costs scale roughly with input plus emitted text
for a fixed name set (ordered name lookup is logarithmic in the set size).
Depth matters: for a single spine of `d` broken calls, the argument and
closing lines require `4 * d²` spaces. Doubling depth from 128 to 256
therefore nearly quadruples output; time and memory cannot stay linear in
input alone as depth increases. The parser caps depth at 256. At that
fixed limit, eight times as many trees took 6.7 times the time and 5.3
times the allocated bytes. For flat lists, 64 times the elements took
54 times the time and 68 times the allocated bytes.
