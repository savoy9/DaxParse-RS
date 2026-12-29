# Format retained DAX (Rust, source build)

Use `dax-format` and `dax-core` from the same checkout. Both use `no_std` +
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
- Use the first input line ending (LF if none) and retain the presence of a
  final newline. Keep comment order, own-line and trailing placement, and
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
`cargo test --locked --release -p dax-format` also checks repeated formatting
at widths 24 and 100 with both switches in every combination on the existing
cases, stress, BMP and fingerprint JSONL sources.

## Cost baseline

Run `cargo run --locked --release -p dax-bench --example format`. Windows
x64, Rust 1.100.1, default style, median of 21 warm runs per row. Includes
validation and dropping the result; excludes the retained input. Allocated
bytes count cumulative heap requests including buffer growth (an upper bound
on additional live heap, **not** peak RSS).

| Shape | Count | Input bytes | Output bytes | Median ms | Allocated bytes |
|---|---:|---:|---:|---:|---:|
| Literal list | 1,024 | 2,049 | 7,170 | 0.38 | 724,655 |
| Literal list | 4,096 | 8,193 | 28,674 | 1.22 | 2,896,955 |
| Literal list | 16,384 | 32,769 | 114,690 | 4.64 | 11,585,711 |
| Literal list | 65,536 | 131,073 | 458,754 | 25.11 | 49,323,847 |
| Addition chain | 1,024 | 2,047 | 8,185 | 0.39 | 585,589 |
| Addition chain | 65,536 | 131,071 | 524,281 | 27.28 | 38,837,913 |
| Depth-256 call trees | 1 | 769 | 263,681 | 0.69 | 1,512,951 |
| Depth-256 call trees | 2 | 1,539 | 529,417 | 1.49 | 2,436,981 |
| Depth-256 call trees | 4 | 3,079 | 1,060,889 | 2.35 | 4,285,041 |
| Depth-256 call trees | 8 | 6,159 | 2,123,833 | 4.89 | 7,981,161 |

Flat widths are computed once in arena order. An explicit stack avoids
recursion on long chains. Costs scale roughly with input plus emitted text
for a fixed name set (ordered name lookup is logarithmic in the set size).
Depth matters: increasing the depth of a single broken spine produces
quadratic indentation up to the parser cap. The last four rows scale the
number of complete trees at that cap, not just shallow calls.
