# Document-local analysis

Use the optional `dax-analysis` workspace crate alongside `dax-core`, or
use the [Python](../crates/dax-py/README.md) or
[TypeScript](../packages/dax-wasm/README.md) bindings in v0.3.0.
No model or engine is involved.

**Source only:** [Structural fingerprints](#structural-fingerprints), literal
inspection and their Arrow selectors require a build of main. They are not in
the v0.3.0 tag or packages. Compare the [source-build declarations](source-signatures.md)
with the [released declarations](signatures.md).

| Request | Rust | Python / TypeScript |
| --- | --- | --- |
| Open | `let a = Analysis::new(&doc)?;` | `a = doc.analysis()` / `const a = doc.analysis()` |
| Measure syntax | `a.metrics()` | `a.metrics()` |
| Group workloads (source only) | `a.fingerprints(Digest, Digest)?` | `a.fingerprints()` |
| Inspect literals (source only) | `a.inspect_literals(Skip, Skip, LiteralMode::Both)?` | `a.fingerprints(["literals", "template"])` |
| Inspect a destination | `a.visible(*call)?` | `a.visible(call)` |
| Inspect the document | `a.graph()` | `a.graph()` |
| Follow one result | `a.traverse(*evaluation, Direction::Above)?` | `a.traverse(evaluation)` |
| Release indexes | `drop(a)` | `a.release()` |

One context borrows the existing revision. No reparse, serialized syntax,
or parallel tree. Rust borrowing prevents edits while a view is in use;
Python and TypeScript reject stale contexts and nodes after an edit, and
all three reject foreign nodes. Binding contexts share one cache per revision;
release evicts it and a later read rebuilds only what it needs. In Rust,
clone records to keep them after the borrow ends. Binding results are already
detached. Keep the original source to recover exact spelling from `span`
(UTF-8 byte offsets in Rust; UTF-16 `start` and `length` in the bindings).

Trivia alone, including comments, gives `InputError::Empty`, `None` or
`undefined`. Any syntax error anywhere gives `InputError::Invalid` with
diagnostics or `SyntaxError` with `code="SyntaxRejected"` and `diagnostics`.
Even an otherwise complete first `EVALUATE` cannot be analyzed separately.
Unterminated comments are invalid. Warnings, unknown names, legal omissions
and semantic errors do not block analysis. Continue using
[syntax](documents.md) for recovered trees, edits, calls, per-statement
ordering, argument slots and comment trivia. A `TOPN` call is not evidence
of paging. For raw inventories without a document, keep using
`ReducedReferences`, `extract_references` or `references`.

## Structural fingerprints

Build from main for this section, including the [Python, TypeScript and Arrow examples](#fingerprints-in-python-typescript-and-arrow).

On a validated `Analysis`, import `dax_analysis::FingerprintMode::*` and
choose `Skip`, `Digest` or `Canonical` for each level, normalized first:

```rust
let keys = a.fingerprints(Digest, Canonical)?;
let l1 = keys.normalized.unwrap();    // 16-byte digest, no canonical buffer
let l2 = keys.parameterized.unwrap(); // digest plus exact canonical bytes
```

Each detached key carries `version`, `level`, `source_kind` and `digest`.
Use the digest for probabilistic grouping. For exact equality request
`Canonical` on both documents and compare the complete bytes at the same
level. Absence of a buffer is not evidence of equality. These are not
semantic cache keys or anonymized text. See the [v1 contract](fingerprint-v1.md)
for literal exceptions, lexical identity, encoding and migration.

The two levels share one walk of the retained syntax. Scopes are resolved
on demand and shared with other analysis operations; no graph, canonical
stream or digest is cached. Only requested byte buffers are materialized.
Drop the analysis before editing and open a new one for the next revision.
There is no subtree, foreign handle or null input to this operation.
`Analysis::new` rejects the entire input as above; `InputError::is_limit_exceeded()`
distinguishes parser/lexer limits without losing diagnostics. Selecting
`Skip` twice returns `FingerprintError::NoLevels`. Unsupported syntax or
encoding limits return `UnsupportedSyntax` or `LimitExceeded`, never partial
keys. See [measured costs and output selection](fingerprint-costs.md).

### Literal inspection

Use `inspect_literals` to request `LiteralMode::Inventory`, `Template` or
`Both`. The first two arguments select L1 and L2 just as for `fingerprints`,
but here `Skip, Skip` requests no keys. Requested keys and inspection reuse
the same [v1 roles](fingerprint-v1.md#closed-l2-roles) in one syntax walk.
No unrequested inventory, template, digest or canonical bytes are built.
The same whole-revision validation and error rules apply, with no partial
results on a limit or unsupported syntax.

```rust
// ROW("Revenue", @P0 + -100)  ->  ROW("Revenue", @P0 + -@p1)
let out = a.inspect_literals(Skip, Digest, LiteralMode::Both)?;
let rows = out.inventory.unwrap();
let t = out.template.unwrap();
assert_eq!(rows[0].slot, None); // OutputName
let slot = rows[1].slot.unwrap(); // 0, not the placeholder suffix
assert_eq!(t.placeholders[slot as usize].text(&t.text), "@p1");
```

Inventory records borrow the document, **even if cloned**. In source order,
each `Literal` reports a lexer `category`, exact `spelling`, UTF-8 byte `span`
and `value` (decoded string/date contents or numeric spelling, no coercion).
`operator` pairs the immediate operator token kind with `Unary`, `Left` or
`Right`, ignoring redundant grouping only. `call` pairs the nearest callee's
source span with its zero-based argument index counting omissions. Neither
field infers a model binding or semantic filter target. Only `Value` has a
`slot`; equal values get distinct slots. `OutputName`, `SortDirection` and
`Uncertain` keep their exact spelling. Unknown or local calls are generic.

Rendering reserves external parameter numbers across the whole revision
(including `@P0` and trivia after `@`), then emits increasing unused `@pN`
markers. `placeholders[slot]` is a UTF-8 byte span **in the template**. Use
that mapping, not text search: marker-like text in comments and quoted
content is not a parameter. All bytes outside slot spans are copied verbatim.
Zero slots produce unchanged text and an empty mapping; no literals produce
an empty inventory. An unrequested product is `None`.

**Values, identifiers and templates are not anonymized.** The template is
for inspection, not a canonical key, formatter or executable replay. Callers
choose their own group representative.

### Fingerprints in Python, TypeScript and Arrow

On a live analysis, `a.fingerprints()` selects both digests. Pass a nonempty
list of distinct fields **instead** to control which products cross the
binding. A single operation can request both levels and inspection in one
walk. The result includes the DAXFP `version` and `source_kind` (`sourceKind`)
and only the requested products. Field names identify the level. Binary
values are detached Python `bytes` or JS `Uint8Array` (compare contents, not
object references). After an edit reopen analysis; old handles reject reads
with `StaleRevision`, but detached results remain usable.

| Python / `analyze_arrow` | TypeScript | Product |
| --- | --- | --- |
| `l1`, `l2` | `l1`, `l2` | 16-byte digest; Arrow fixed-size binary |
| `l1_canonical`, `l2_canonical` | `l1Canonical`, `l2Canonical` | Complete canonical binary stream for exact comparison |
| `literals` | `literals` | Source-ordered list of literal records, including protected literals |
| `template` | `template` | Source-preserving text **and** a `placeholders` list indexed by slot |

Literal records have `slot`, `category` (lexer token kind), `spelling`,
`value`, `role`, `start`, `length`, `operator` (token kind), `side`,
`call_start`, `call_length` and `argument` (`callStart`, `callLength` in
TypeScript). Absent context or slots use nulls (`None` / `undefined`).
All ranges here use UTF-16 code units: literal and callee spans address the
original source; each `{start, length}` in `placeholders` addresses the
**template**. Do not slice a Python string by UTF-16 indices:

```python
import dax_parse as dax

a = dax.Document('ROW("😀", @P0 + 42)').analysis()
out = a.fingerprints(["l2", "literals", "template"])
span = out["placeholders"][out["literals"][1]["slot"]]
i, n = span["start"], span["length"]
assert out["template"].encode("utf-16-le")[2*i:2*(i+n)].decode("utf-16-le") == "@p1"
```

In Arrow, mix these selectors with other facts, e.g.
`dax.analyze_arrow(values, ["calls", "l2", "literals"], "Query")`.
Each non-null row is parsed once. Digests alone do not build canonical
buffers, inventories, templates or a graph. After the requested fields,
`template` adds `placeholders`; any fingerprint selection adds a nullable
`fingerprint_error` string. Rejected rows retain `status` and diagnostics,
including limit codes such as `DAXP1007`; parser limits also set
`fingerprint_error="LimitExceeded"`. If fingerprinting itself fails,
`UnsupportedSyntax` or `LimitExceeded` nulls the selected fingerprint
products together, **not** other valid analysis facts or parse status.
Scalar computation raises `DocumentError` (JS: a coded `RangeError`) with
that code; parse rejection remains `SyntaxError` with diagnostics. Arrow
buffer offset overflow rejects the batch; use smaller chunks. No repaired
or text-based keys. Valid empty inventories and mappings are `[]`, not null.

Each Arrow product field carries `dax.spec=DAXFP`, `dax.version=1`,
`dax.level=1` or `2` (inspection describes L2) and `dax.source_kind`.
Read `report.type.field("l2").metadata` **before** extracting the array.
Persist those fields in an Arrow schema or keep the four values in a table
manifest per key column. Spark uses `binary` for the digest and may discard
metadata during projections or writes. The example copies metadata onto
Spark fields; for sinks that drop it, persist the manifest separately. Never
pool unlike contexts. Group across models or add tenant/model columns to
group within them; neither is part of the DAX identity.

Install the [Python wheel built from main](../crates/dax-py/README.md) and
PyArrow, then run the [Python/Arrow example](../examples/fingerprints.py) with
`python examples/fingerprints.py` (add `--spark` with PySpark 4, pandas,
a full Java 17 runtime and the same worker Python). For the
[WASM package built from main](../packages/dax-wasm/README.md#build-and-measure), run the
[TypeScript example](../packages/dax-wasm/examples/fingerprints.ts) with
`node --experimental-strip-types packages/dax-wasm/examples/fingerprints.ts`.
Four executions give three exact texts, two L1
groups, one L2 group and one unclassified event. Deduplicate exact sources
within a source kind and parse configuration, join back to **every** event,
and explode literal details separately from execution metrics. The first
valid event by ID supplies the representative template here, not the digest.

For workload grouping start with `["l2"]` (`Skip, Digest` in Rust). Add
`"l1"` in the **same** request when tracking normalized variants. Persist
context and diagnostics. Fetch templates and literals only for chosen
representatives or detail rows. For exact grouping, compare canonical bytes
for **all distinct captures** in a candidate group, not just its representative.
The [cost study](fingerprint-costs.md) explains why the two levels and
variable-size products remain independently selectable.

## Identities and uses

`outputs()` gives result IDs and spans (one compilation unit, or each
`EVALUATE` and any separate query-level visual shape). `declarations()` and
`occurrences()` share a lazy scope index. Both lists are in source order.
Use IDs to join **only within this revision or Arrow row**. They are not
input handles. Select a live declaration or expression by navigating syntax,
not by passing a name, detached ID or extracted text.

`visible(node)` returns the effective lexical declaration IDs at node entry,
including local functions. Each declaration has its syntax kind, decoded
name, optional qualifier, name range and optional `shadowed` ID. Local
parameters and ordinary variables activate after their default or initializer
and expire at the end of the lambda or block. Thus moving an expression to
`TOPN` can change its visible set. A subtree still captures outer variables.

Two deliberate reference changes from the pinned behavior apply to syntax
and analysis, including the reduced extractor:

* `DEFINE VAR a=b VAR b=3 EVALUATE {a}` binds `b` forward. In
  `VAR a=b VAR b=3 RETURN a` it does not. Duplicate simultaneous names
  yield a `Variable` occurrence without a declaration, not a last-wins binding.
* `VAR Dispatch=2 RETURN 'Dispatch'` binds the standalone quoted use;
  `Dispatch[Units]` is still a qualified column candidate. A quoted VAR
  **declaration** is still a syntax error. Bare names retain the ASCII grammar.

An occurrence gives its syntax kind, decoded name and qualifier, original
range, `owner`, optional `target`, `ambiguous` flag and zero-based nearest
call `argument` slot. A function call is a use of its callee; its arguments
are not substituted into the function body. A target is a proven lexical
identity or unique local function. No target means an external candidate
unless `ambiguous` is true. Repeated query definitions and model-dependent
matches are not proof. For instance, `DEFINE MEASURE T[Units]=11` does not
prove that `SUMX(Dispatch,[Units])` uses the measure rather than a row column.
Delimited model candidates compare decoded Unicode lowercase spellings,
not model collations. No function catalog, external definitions, model
binding or evaluation context is inferred.

For `VAR a=[Revenue] VAR b=VAR c=a*[Rate] RETURN c+[Adjustment] RETURN b`,
the result uses `b`, `b` uses `c` and owns `[Adjustment]`, `c` uses `a` and
owns `[Rate]`, and `a` owns `[Revenue]`. Filter occurrences by `target` to
get direct uses. Declarations absent from all targets are unreferenced.

## Relationships

`graph()` includes all unique owner-to-target `edges`, even in unused
declarations. `sites` are zero-based indexes into `occurrences()` in source
order. External or ambiguous uses have no edge. `cycles` lists exactly the
declaration IDs on cycles. `reachable` includes all document outputs and
their transitive dependencies. In `VAR a=1 VAR b=a RETURN 42` neither local
is reachable, but only `b` has no direct use.

`traverse(node, direction)` restricts the graph to the requested family;
`reachable` includes the selected root. Use `parents` for direct dependencies,
`children` for direct dependents, `above` (binding default) or `below` for
transitive walks, and `full` for their union, not cousins of a shared parent.
Rust uses the corresponding `Direction` variants. A selected expression gets
a temporary result identity for its direct uses. A function body can reach
parameters without any query calling the function. Graph measurements on a
selection refer to the returned relationships. `max_chain` (`maxChain`)
counts edges between reachable declarations, excluding output edges:
`c -> b -> a` is 2. Independent declarations give 0; a reachable cycle
gives `None`, `undefined` or Arrow null.

## Costs and columns

`metrics()` never resolves names or builds a graph. Fields below use Rust,
Python and Arrow names; TypeScript uses camelCase.

| Fields | Rule |
| --- | --- |
| `calls`, `max_call_depth` | Each call counts once. Only calls increase call depth. |
| `max_expression_depth` | Literal or reference (including `@p`) 1; call or operator adds 1 above its deepest operand. A callee is not another depth. Parentheses, list wrappers and omissions do not add depth. `SUMX(Sales, ABS(Sales[Amount] + 1))` gives 4 and call depth 2. |
| `argument_slots`, `supplied`, `omitted` | `RANKX(Sales, [Revenue], , DESC, DENSE)` gives 5, 4, 1. |
| `references` | Syntax occurrences including callees, not distinct names or declaration targets. |
| `variables`, `max_scope_depth` | Count VARs, then nested VAR blocks. Three sequential VARs have depth 1. A DEFINE group with VARs encloses all EVALUATE statements, so a VAR block inside one of them has depth 2. |

`dax.analyze_arrow(array, ["calls", "max_call_depth"], source_kind="Expression")`
returns a struct array or chunked struct column. It always includes `status`
and a list of `diagnostics` matching the scalar format. Select any nonempty
combination of the structural fields, `outputs`, `declarations`, `occurrences`,
`edges`, `cycles`, `reachable` and `max_chain`. Builds from main also support
the [fingerprint fields](#fingerprints-in-python-typescript-and-arrow).
Only `edges`, `cycles`, `reachable` and `max_chain` require the graph.
Lists of facts contain structs; cycles, reachable IDs and edge sites
are lists of integers. The input order, row count and chunk boundaries stay
intact. `null`, `empty` and `invalid` rows have null analysis values; `valid`
rows keep actual zeros and empty lists. Include the input row key when
exploding nested lists. Use `extract_references_arrow` for syntax alone.

## Run consumers from the repository root

* [Rust](../crates/dax-analysis/examples/local.rs): `cargo run --locked -p dax-analysis --example local`.
* [TypeScript](../packages/dax-wasm/examples/analysis.ts): build the package, then `node --experimental-strip-types packages/dax-wasm/examples/analysis.ts` with Node 22.6+.
* [Python and Arrow](../examples/analysis.py): use the [cookbook wheel and PyArrow](../examples/cookbook/README.md#python-names-and-comment-preserving-edits), then `python examples/analysis.py`. With a compatible Java, PySpark and pandas, add `--spark` to run `mapInArrow` and `explode` locally. Set `PYSPARK_PYTHON` to the same interpreter for workers.
