# DAX structural fingerprints, version 1

This is the normative contract for [#6](https://github.com/savoy9/DaxParse-RS/issues/6),
implemented in [unreleased document analysis](analysis.md#structural-fingerprints).
The [shared vectors](../fixtures/fingerprint-v1.jsonl)
are synthetic. Rust, Python, TypeScript and Arrow must consume the same file.

Two accepted documents belong to the same workload at a level **if and only
if their complete canonical bytes at that level are equal**.

* **L1 (normalized):** retain ordered syntax, normalized names and lexical
  identities, and the exact spelling of every literal.
* **L2 (parameterized):** keep that structure but replace each ordinary
  literal independently with its lexical category. Keep output labels and
  direct sort controls as specified below.

For example, changing `100` to `500` in `EVALUATE FILTER(Sales, Sales[Amount] > 100)`
changes only L1. Changing `>` to `>=` changes both. Neither level measures
execution, model identity, exact source text, semantic equivalence or result
equality. There is no identifier-abstraction level. Even L2 can reveal names
and values; neither level provides anonymization or a result cache key.

## Input and normalization

Use the explicit source kind and the **entire** retained document revision.
The syntax baseline is the [DaxParse-RS grammar at 2fdcb7a](https://github.com/savoy9/DaxParse-RS/tree/2fdcb7a98d0ebcb9543d40709363d733ac7d6c8b/crates/dax-core/src/parser).
Use [analysis validity](analysis.md): absent input where supported is `null`;
no tokens other than EOF and only well-formed trivia (including zero text)
is `empty`, even if the parser synthesized missing syntax. Otherwise any
lexical or syntax error anywhere is `invalid`, including an unterminated
comment or a bad second statement. Warnings, unknown names, legal omissions
and semantic errors alone are `valid`. Preserve diagnostics. Only `valid`
can yield keys. Reject stale/foreign handles; report unsupported syntax
and exceeded limits distinctly (including parser limit diagnostics).
Never hash a recovered fragment, skip unknown syntax, wrap counts or truncate.

Apply these rules in order:

1. Resolve lexical identities on the original syntax as below. Do not
   infer identity from rewritten text.
2. Traverse the compilation unit in source order, including unused
   definitions, annotations, visual shapes, every evaluation, ordering and
   start clauses. Drop all trivia and EOF. Replace each
   `ParenthesizedExpression` (including its two delimiters) by its sole
   expression, recursively. Never reparse the result: `(a+b)*c` and `a+b*c`
   have different trees. Keep row/tuple and table constructors, argument
   lists, separators, empty lists and each omitted argument. `F()`, `F(,)`
   and `F(BLANK(),)` differ. Retain leading `=` when accepted. No sorting,
   reassociation, constant folding, substitution or call evaluation.
3. Encode names and other tokens as below, preserving individual token
   boundaries. Comment markers inside delimited tokens are content.
4. Classify literal occurrences on this structure, then emit the chosen
   stream. All role tests depend only on information retained by L1,
   including local function names. Thus for a fixed version and source kind
   L1 equality implies L2 equality by construction, not by a runtime check.

### Names and bindings

Decode a quoted name by removing the outer single quotes and replacing
each doubled `''` with one `'`. For a bracketed name remove the outer
brackets and replace each `]]` with one `]`. Do not trim. For matching
identifiers and for encoding **all** name classes, keywords (including
contextual words), hints and external parameter names, map ASCII `A`-`Z`
to `a`-`z` only. Leave every other Unicode scalar unchanged; no locale,
Unicode case tables or normalization. In particular `[É]` and `[é]` differ.
Never apply this mapping to any literal, including a date prefix.

* Bare and single-quoted names in equivalent positions share one atom.
  Keep bracketed names distinct. Preserve qualification, dotted segments,
  variation names, callee position and `@` as separate syntax. `Sales`,
  `[Sales]`, `@Sales`, `Sales[Units]` and `[Units]` are not interchangeable.
  Never replace a qualifier, external parameter, function name, query-defined
  measure, table, column, entity or M parameter with a local ordinal.
* Use the [lexical scopes](analysis.md#identities-and-uses), not a model or
  dependency graph. A block VAR or lambda parameter becomes visible **after**
  its initializer or default through the end of its block or lambda.
  Later declarations shadow earlier ones; nested scopes capture the nearest
  active binding and restore the outer one on exit. All query `DEFINE VAR`s
  are simultaneous throughout the query, including their own initializers.
  Matching multiple such declarations at the same name is ambiguous, even
  if unused. Only standalone bare or single-quoted expression names can
  use these bindings. An inner active binding can hide an ambiguous group.
* Number all VAR and lambda parameter declarations together from zero in
  document order of their **name tokens**, including ambiguous declarations;
  restart only at a new document. For a unique binding emit its ordinal
  at declaration and at each proven use (including forward references).
  For duplicate simultaneous declarations and their ambiguous uses emit the
  normalized name instead. Keep all other names by spelling under the rules
  above, including ambiguous model candidates. Query function declarations
  have a separate, query-wide namespace; even a unique target retains its
  name. Use no runtime IDs.

## Closed L2 roles

Number argument positions from **zero**, counting omissions, including a
trailing omission. A direct literal is the entire supplied argument after
group removal. A sign is a prefix operator: `-1` is not a direct literal.
`TRUE()`, `DATE(...)` and `BLANK()` remain calls. Test each call separately:
an outer role never protects literals inside a compound expression, list,
tuple or nested call. Inner calls still apply their own rules.

Recognize only a bare, single-segment callee in the following tables after
ASCII mapping, and only if **no** query function of that name exists
(one or multiple matches both disqualify it). Dotted, unknown, local and
ambiguously local callees are generic: no protection at that call. Do not
consult an evolving function catalog.

For these fixed positions protect **any direct literal** in an indicated
position, even in an incomplete pair. `k` ranges over nonnegative integers
while the position exists. Missing or omitted positions contribute no
literal and never shift the pattern.

| Callee | Protected positions | Other positions |
| --- | --- | --- |
| `ROW` | name `2k` | value `2k+1` |
| `ADDCOLUMNS` | name `1+2k` | table 0, then values |
| `DATATABLE` | name `2k` before the final data argument in `name,type,...,data` | types and data |
| `TOPN` | direction `3+2k` | count 0, table 1, then order expressions |
| `TOPNSKIP` | direction `4+2k` | count 0, skip 1, table 2, then order expressions |
| `RANKX` | direction 3 only | table, expression, value, ties |
| `CONCATENATEX` | direction `4+2k` | table 0, expression 1, delimiter 2, then order expressions |

For `DATATABLE` require an odd argument count of at least three and a
final table constructor. Otherwise the layout is uncertain: retain all
direct literals at this call. Nested data cells remain ordinary.

Variable positions use the following scans. **Uncertain** means retain the
exact spelling of every direct literal in the unconsumed suffix, then stop
that scan. Do not backtrack or guess from model types. A column below is a
bracketed, qualified or variation name. A label pair consumes a direct
string and the next argument (a value, even if a string or omitted); a
final unpaired label is retained. Protect the label, not the value.

* `SELECTCOLUMNS`: skip table 0. At each step consume a column alone
  (implicit name) or a label pair (explicit name). Anything else is uncertain.
* `GROUPBY`, `SUMMARIZE` and `SUMMARIZECOLUMNS`: first consume only the
  prefix specified below. Then consume label pairs only. At any expected
  label, an omission or anything other than a direct string makes the
  remaining suffix uncertain. Never skip an unrecognized argument to find
  a later label or resume the prefix after a label pair.
* `ROLLUPADDISSUBTOTAL`: a group key is a column or a recognized bare
  `ROLLUPGROUP(...)` (same callee exclusion rule). Consume repeated
  `key, direct-string-name` pairs with an optional filter before each pair
  (grand total first, then group level) and an optional trailing filter.
  A filter is an omission or supplied nonliteral. At each step prefer a
  pair at the current position; otherwise consume one filter and try a
  pair immediately after it. A sole remaining filter ends the scan. If
  neither pattern fits, the remainder is uncertain. Protect each name.

| Callee | Grouping and filter prefix (after removing redundant grouping) |
| --- | --- |
| [GROUPBY](https://learn.microsoft.com/en-us/dax/groupby-function-dax) | Skip table slot 0. Consume zero or more consecutive columns only. |
| [SUMMARIZE](https://learn.microsoft.com/en-us/dax/summarize-function-dax) | Skip table slot 0. Consume zero or more consecutive columns, then at most one recognized bare [ROLLUP](https://learn.microsoft.com/en-us/dax/rollup-function-dax) call. Apply the same callee exclusions as above: dotted, local and ambiguously local calls do not qualify. Test the callee, not the types of its arguments. |
| [SUMMARIZECOLUMNS](https://learn.microsoft.com/en-us/dax/summarizecolumns-function-dax) | Start at 0. Consume the initial run of supplied nonliteral arguments as possible grouping or table-filter expressions. Do not infer their result types. |

For example, `GROUPBY(T,[C],F(),"v","A",1)` stops at `F()`. The strings
and `1` are all retained, so changing `"A"` to `"B"` changes L2. In
`SUMMARIZECOLUMNS(T[C],F(7),"v","A")`, `F(7)` is a possible filter:
`"v"` is a label, while `7` and `"A"` are ordinary.

Everything else is ordinary, including `FORMAT` format/locale strings,
counts, offsets, ranking values, delimiters and `TREATAS` elements. Number
ordinary occurrences from zero in source order across the entire document.
Each gets a fresh slot even for repeated equal values; protected and
uncertain literals have no slot. The slot number is implicit in traversal
order, not serialized. Neither call arity nor constructor cardinality changes.

## Binary grammar

All tag values below are hexadecimal bytes. `u32` means exactly four
unsigned little-endian bytes. `text` means `u32` UTF-8 **byte** count then
that many UTF-8 bytes, no terminator, BOM insertion, padding or escaping.

```text
stream = 44 41 58 46 50 00  01  level  source-kind  root
level  = 01 (L1) | 02 (L2)
root   = one compilation-unit node
node   = node-tag u32(child-count) child ...   # exactly child-count children
child  = node | atom
```

The first six bytes are ASCII `DAXFP` and NUL; the next byte is the
fingerprint specification version. Emit each node in preorder, counting
only its immediate children **after** normalization. Use the baseline's
ordered mixed node/token children, not a nodes-only iterator. No end tags
or trailing bytes. Tags are fixed protocol constants, not enum ordinals.

| Source kind | Byte | Root tag |
| --- | --- | --- |
| Expression | 11 | 01 |
| Measure | 12 | 01 |
| CalculatedColumn | 13 | 01 |
| CalculatedTable | 14 | 01 |
| CalculationItem | 15 | 01 |
| FormatStringExpression | 16 | 01 |
| RowLevelSecurity | 17 | 01 |
| DetailRows | 18 | 01 |
| DataCoverage | 19 | 01 |
| UdfBody | 1a | 02 |
| Query | 1b | 03 |
| VisualCalculation | 1c | 04 |
| FormulaDefinition | 1d | 05 |

Node tags (each entry names one baseline production):

```text
01 ExpressionCompilationUnit       02 UdfBodyCompilationUnit
03 QueryCompilationUnit            04 VisualCalculationCompilationUnit
05 FormulaDefinitionCompilationUnit
10 PrefixUnaryExpression           11 BinaryExpression
12 MembershipExpression            13 CallExpression
14 VariationExpression             15 QualifiedName
16 DottedName                      17 ArgumentList
18 Argument                        19 OmittedArgument
1a VariableExpression              1b VariableDeclaration
1c ReturnClause                    1d TableConstructorExpression
1e RowConstructorExpression        20 LambdaExpression
21 ParameterList                   22 Parameter
23 ParameterTypeClause             24 TypeHint
25 SubtypeHint                     26 PassingModeHint
27 DefaultValueClause              30 EvaluateStatement
31 OrderByClause                   32 OrderByItem
33 StartAtClause                   34 DefineSection
35 MeasureDefinition               36 ColumnDefinition
37 TableDefinition                 38 QueryVariableDefinition
39 FunctionDefinition              3a MParameterDefinition
3b EntityDefinition                3c DefinitionAnnotation
40 VisualShapeClause               41 VisualAxisClause
42 VisualGroupClause               43 VisualTotalClause
44 VisualDensifyClause
```

Replace each `IdentifierName`, `QuotedName`, `BracketedName` and
`LiteralExpression` **including** its token with one atom. A VAR or
parameter declaration's name token is likewise one atom. Use the most
specific applicable row; every remaining token is `80`.

For the [source-build argument extensions](v1.0.1-spec.md#rust-grammar-extensions),
`AxisPair` and `SortDirection` are transparent: the `Argument` counts
the two or three contextual words as direct `80` atoms in source order.
There is no new wire tag or literal slot. In `T.INV.2T` and `T.DIST.2T`
calls, `2T` is a single name atom inside `DottedName`. No previously valid
input needs a different encoding.

| Atom tag | Payload |
| --- | --- |
| `80` | `text` ASCII-lowercased token spelling, including punctuation, operators, keywords and hint words |
| `81` | `text` decoded, normalized bare or quoted name |
| `82` | `text` decoded, normalized bracketed name |
| `83` / `84` | `u32` lexical ordinal at declaration / use |
| `85` / `86` | `text` normalized ambiguous VAR name at declaration / use |
| `90` `91` `92` `93` `94` | `text` exact literal token spelling: integer, decimal-point, scientific, string, date respectively |
| `a0` `a1` `a2` `a3` `a4` | **no payload**: ordinary L2 slot in the same category order |

Use the lexer category, not the parsed value. Spelling includes leading
zeros, exponent case/sign, delimiters, doubled quotes and date introducer.
L1 always uses `90`-`94`; L2 uses those tags only for retained literals.
For `Expression` source `1`, L2 ends in `01 01 00 00 00 a0` (root, one
child, integer slot).

## Digest and compatibility

Hash the entire stream, including the header, with standard
`XXH3_128bits_withSeed` (xxHash 0.8.2 semantics, unsigned 64-bit seed **0**,
default secret). Return exactly 16 bytes: `high64` big-endian then `low64`
big-endian (`XXH128_canonicalFromHash`), not the native struct layout.
Retain version, level and source kind alongside each digest. Digest grouping
is probabilistic. To compare exactly, compare complete canonical bytes,
retained or recomputed from source or syntax under the same contract.
There is no reverse lookup or AST interchange guarantee.

Parser upgrades and all bindings must reproduce v1 bytes for v1 inputs.
Adapt internal changes to these productions; if that is impossible, report
unsupported rather than silently changing a key. A change to equality,
classification, encoding or hashing requires a new specification version.
During migration, support both versions for at least one release, dual-write
separate versioned keys and backfill from retained inputs before switching
readers. Never compare across versions or derive new keys from old hashes.

## Checking the vectors

Each UTF-8 JSON line has a unique `id`, explicit `kind`, `source` (string
or null), and `status` under default parse options for that kind. Only
valid rows have `l1` and `l2`: opaque group labels, compared within each
level across the **whole file**. Equal labels require equal streams and
different labels require different streams. `slots` lists the zero-based
indices of ordinary literals among **all** literal tokens in source order;
array position is the L2 slot number. An empty array means zero slots.

Representative rows also contain `golden`: `l1` and `l2` each hold
`[stream_hex, digest_hex]` in byte order. Check the stream independently
by expanding the tags and counts above. For example, with Python's `xxhash`
package, recompute each digest **from the supplied bytes**, not a binding:

```python
import json
from pathlib import Path
import xxhash

for line in Path("fixtures/fingerprint-v1.jsonl").read_text(encoding="utf-8").splitlines():
    row = json.loads(line)
    for level, (stream, digest) in row.get("golden", {}).items():
        assert xxhash.xxh3_128(bytes.fromhex(stream), seed=0).hexdigest() == digest, (row["id"], level)
```

Use the same expectations for scalar and batch inputs, not regenerated
snapshots. The four rows `event-1` through `event-4` represent four events,
three exact texts, two valid L1 groups, one valid L2 group and one rejected
event. Capture deduplication and representative selection are consumer work.

## Rust baseline

Non-normative, synthetic only. For the final, execution-weighted comparison,
Arrow storage and output decision see [fingerprint costs](fingerprint-costs.md).
For the historical unweighted shapes, from the workspace root run
`cargo run --release --locked -j 2 -p dax-bench --example fingerprint`.
The tables below used five batches at the [digest](https://github.com/savoy9/DaxParse-RS/tree/fd9ce560dfdcc9eb3e43e9007ae08618bb50fe21)
and [inspection](https://github.com/savoy9/DaxParse-RS/tree/279e669c79c6110d6d06601e3310a1618c736f9d) revisions.
The current CSV reports p50 and p95 over 21 batches, throughput and one warmed
operation's allocation calls and cumulative requested bytes (not peak RSS).
Short expressions run separately. The queries use `TREATAS` string lists
with a non-BMP character in each literal. At each matched UTF-16 length
from 64 to 12,288, vary literal width and hence slot count. These cases
are not weighted or representative workload estimates.

Example run, rustc 1.100.1, x86-64 Windows, microseconds per document.
Validate and parse reuse separate arenas. Retained measures only digest
work on a warmed `Analysis`. Combined includes copying source, parsing a
fresh owned `Document`, opening analysis, resolving any scopes, hashing
and dropping the document. `open` in the CSV omits hashing and resolution.

| Shape | UTF-16 | Slots | Validate | Parse | Retained L1 / L2 / both | Combined L1 / L2 / both |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Expression | 3 | 2 | 0.05 | 0.07 | 0.21 / 0.21 / 0.29 | 0.73 / 0.69 / 0.78 |
| Expression with VAR | 29 | 1 | 0.21 | 0.31 | 0.75 / 0.73 / 1.01 | 2.68 / 2.71 / 2.80 |
| Narrow | 896 | 109 | 3.90 | 4.34 | 5.82 / 5.02 / 7.77 | 12.26 / 10.59 / 13.54 |
| Wide | 896 | 6 | 0.41 | 0.50 | 0.86 / 0.76 / 1.14 | 2.32 / 1.83 / 2.23 |
| Narrow | 1,792 | 221 | 8.79 | 10.43 | 12.76 / 10.56 / 14.81 | 23.54 / 21.56 / 29.75 |
| Wide | 1,792 | 13 | 0.69 | 0.81 | 1.19 / 1.38 / 1.54 | 2.78 / 3.03 / 3.86 |
| Narrow | 3,584 | 445 | 15.24 | 16.95 | 22.04 / 18.80 / 28.97 | 44.35 / 42.50 / 50.59 |
| Wide | 3,584 | 27 | 1.38 | 1.38 | 2.03 / 1.58 / 2.71 | 4.69 / 5.26 / 5.14 |
| Narrow | 12,288 | 1,533 | 62.36 | 57.57 | 76.84 / 66.88 / 100.44 | 173.34 / 149.88 / 186.62 |
| Wide | 12,288 | 95 | 4.03 | 4.42 | 11.44 / 4.45 / 7.73 | 12.72 / 10.67 / 14.11 |

**Preliminary:** The wide `TREATAS` row at 12,288 UTF-16 units used only
32 iterations per batch. Retained L1 alone took 11.44 µs versus 7.73 µs
for both levels. Exclude this row from output-selection cost comparisons.

At 1,792 units the retained pair processed about 67,500 narrow or 651,000
wide queries/s. Both used zero allocations, as did warmed validation and
parsing across these inputs. The combined pair allocated 58,106 bytes in
18 calls and 10,058 bytes in 12 calls respectively. The retained VAR case
allocated 192 bytes in two calls for the transient ordinal map. Small
timing differences can reverse between samples; compare shapes, not ranks.

Rejected inputs run separately, without hashing. Opening the truncated
1,791-unit query took 11.06 microseconds; the 1,792-unit malformed query
took 13.96. Integrated bindings, output storage and wider workload
characterization are outside this baseline.

### Incremental inspection costs

The same command now also measures [literal inspection](analysis.md#literal-inspection)
on a warmed analysis. Compare `retained_l2` (digest only) to
`retained_l2_inventory`, `retained_l2_template` and `retained_l2_inspection`
(digest plus both products). `retained_inventory` requests no key. Timings
include materializing and dropping outputs, including the template's scan
for reserved parameters, but not parsing. Synthetic inputs only, with no
workload weights. The two large `TREATAS` cases check complete inventory
and placeholder counts before timing.

Microseconds per document, median of three separate runs of the five-batch
benchmark on x86-64 Windows, rustc 1.100.1. Compare within this table, not
across runs of the earlier baseline; host scheduling affects small timings.

| Shape | UTF-16 | Slots | L2 | Inventory only | L2 + inventory | L2 + template | L2 + both |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Expression | 3 | 2 | 0.29 | 0.27 | 0.41 | 0.50 | 0.61 |
| Expression with VAR | 29 | 1 | 0.97 | 0.68 | 1.00 | 1.31 | 1.46 |
| Narrow | 1,792 | 221 | 13.90 | 12.60 | 16.38 | 18.97 | 26.25 |
| Wide | 1,792 | 13 | 1.35 | 1.14 | 1.69 | 1.81 | 2.33 |
| Narrow | 262,144 | 32,765 | 1,917.64 | 3,327.35 | 4,144.92 | 3,085.06 | 5,104.61 |
| Wide | 262,144 | 2,047 | 104.48 | 114.30 | 183.00 | 168.52 | 218.08 |

L2 alone allocated nothing on the list queries. At 1,792 units, adding both
products cost 12.35 microseconds and 48,514 cumulative allocated bytes for
narrow literals versus 0.98 microseconds and 2,674 bytes for wide literals.
At 262,144 units both products allocated 6,749,826 and 390,786 bytes
respectively. Inventory borrows unescaped text; these numbers include
buffer growth, not retained output size or peak memory.
