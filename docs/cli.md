# daxparse: validation, inspection and analysis

Build from this checkout with `cargo install --locked --path crates/daxparse`,
or replace `daxparse` below with `cargo run --locked -p daxparse --`.
Use an edition 2024 Rust toolchain. This is the proposed 0.4 interface,
not a registry package or a promise of 1.0 compatibility. The
[v0.3.0 release](https://github.com/savoy9/DaxParse-RS/releases/tag/v0.3.0)
has library artifacts, **not** standalone `daxparse` binaries.

```sh
daxparse -e 'SUM(Sales[Amount])'
daxparse check --query -e 'EVALUATE Sales'
daxparse tokens --format jsonl -e '1 + 2' -e 'F(1'
daxparse tree --full -e '1 /*note*/ + 2'
daxparse refs --json -e 'VAR x = [A] RETURN x + Sales[Amount]'
daxparse analyze --select metrics,dependencies,l2 -e 'VAR x = 1 RETURN x'
daxparse fingerprint --level l2 --canonical --json -e '1 + 2'
daxparse literals -e 'ROW("Name", 42)'
daxparse template --json -e 'ROW("Name", @P0 + 42)'
daxparse context --at 1:6 -e 'F(1, '
daxparse explain --diagnostic 0 -e 'F(1'
daxparse fix --diagnostic 0 -e 'F(1'
daxparse rename --offset 4 --to amount -e 'VAR x=1 RETURN x'
echo '1 +' | daxparse check --quiet
```

`check` is the default. With no inputs, `daxparse` reads piped stdin or
prints help on a terminal. `--help` lists every source kind and runnable
examples. The default is `Expression`, even for a file containing a query.
Use `--kind NAME` (case insensitive) or `--query` for `--kind Query`.

## Input and coordinates

Mix repeatable `-e TEXT`, paths, quoted globs and a single `-` for stdin.
Other positional arguments are paths, not DAX. Use `--` before a path that
looks like an option or command. An existing literal file wins over a glob.
Inputs run in argument order. Each expansion is sorted by path; the first
occurrence of each file wins, including links. An unmatched pattern is an
error, not a successful check of zero files.

```sh
daxparse check 'measures/*.dax' -e '[Revenue]' other.dax
daxparse --recursive measures --json --output report.json
daxparse tree --recursive 'queries/**/*.dax' --query
```

Use `--recursive` to walk a directory (`.dax` files, case insensitive)
or expand `**`. With this flag a basename pattern also matches descendants
of its literal directory prefix. Traversal respects `.gitignore`, skips
`.git` and does not follow nested directory symlinks. Explicit files can
have any extension. Quote globs to let the CLI control sorting and errors.

Files and stdin must be UTF-8 (optional BOM) or BOM-marked UTF-16 LE/BE.
Decoding is strict and removes one encoding BOM. Inline text is already
decoded. Spans are zero-based `[start, end)` in UTF-16 code units by
default. `--offset-unit utf8` selects bytes **in decoded UTF-8**, not
positions in the original file encoding. Diagnostic line and column
numbers are always one-based with UTF-16 columns; CRLF is one break.

## Interactive assistance

These four commands demonstrate [application editor APIs](editor.md) on
**one** decoded document, not a batch. They use the same input expansion
and alias checks as `check`. No model, in-place updates, arbitrary edits,
diffs or bulk fixes. For a live buffer keep a library document instead.

```sh
# Navigate a proven use even before the call is complete.
daxparse context --at 1:18 --json -e 'VAR x=1 RETURN F(x, '
daxparse context --offset 20 -e 'VAR x=1 RETURN F(x, '
# Read all diagnostics, then select the missing closer, not the missing argument.
daxparse explain -e 'F(1,'
daxparse explain --diagnostic 1 --json -e 'F(1,'
daxparse fix --diagnostic 1 -e 'F(1,'
# Use a local parameter, not an external @parameter.
daxparse rename --kind UdfBody --offset 6 --to arg -e '(x, y=x) => x+y'
```

`context` and `rename` take exactly one cursor. `--at LINE:COLUMN` uses
one-based UTF-16 columns even with `--offset-unit utf8`. `--offset N`
counts from zero in the selected unit. EOF is a valid gap. Out-of-range
positions and positions splitting a scalar are usage errors, never rounded.
`context` includes neighbors (left, right), calls (innermost first, zero-based
argument positions), prefix expectations, visible declarations, definition
and references. Read confidence per fact: `Partial` can help while typing;
`Unavailable` is not a proven empty list. Spans refer to the input, so
`--include-source` lets a consumer display the corresponding spellings.

`diagnostics[].index` is the zero-based ordinal in this input's raw report,
also printed with human diagnostics. `explain` adds `explanations` for all
indices or just `--diagnostic N`, without filtering or renumbering the
raw report. `observed` and `related` locate recovery evidence; `grouped`
links other indices, not additional edits. `suggestion` is display text
only when the library verified a correction, otherwise null. Use the
same input, kind and index for `fix --diagnostic N`. An absent index is a
usage error. One correction may expose more diagnostics; validate again.

`rename --to NAME` accepts only a local VAR or lambda parameter at the
declaration or a resolved use. Capture, duplicates, bad identifiers,
invalid syntax and model references are refused. `fix` and `rename`
write only the verified DAX to stdout by default (UTF-8, no encoding BOM).
Comments, whitespace, CRLF and the presence or absence of a final newline
are preserved outside changed spellings. Never redirect onto the input:
the shell can truncate it before `daxparse` starts. Use `--output` for
another path instead.

With `--json` or `--format jsonl`, `status`, `valid`, `diagnostics` and
optional `source` describe the **input**. `fix` also reports the selected
`diagnostic`. Success adds `rewritten` (the requested output, even without
`--include-source`). A refusal returns 4 with no human stdout, or a machine
result with `rewritten: null` and `refusal` containing `reason` and `span`.
Refusal never installs a named output, even with `--overwrite`.

### Cookbook: shell, CI and applications

With `daxparse` on PATH, run in Bash from a scratch directory. `pipefail`
keeps a refused operation from being masked by a later stage.

```sh
set -eo pipefail
printf 'VAR x=1\r\nF(x)' | daxparse fix --diagnostic 0 |
  daxparse rename --offset 4 --to amount | daxparse check --json --include-source

# CI: fail the step on errors, warnings or unmatched inputs.
mkdir measures
printf '%s\n' 'SUM(Sales[Amount])' > measures/revenue.dax
daxparse check --kind Measure --recursive --deny-warnings --quiet measures

# Keep row identity through a typed IPC stream, without grouping rows.
printf '%s\n' '{"id":1,"dax":"F(1)"}' '{"id":2,"dax":"F("}' '{"id":3,"dax":null}' |
  daxparse analyze --input-format jsonl --select calls --keep id,dax --format arrow |
  daxparse analyze --input-format arrow --select calls,l2 --keep id --format jsonl
```

The first pipeline returns `VAR amount=1\r\nRETURN F(amount)` in `source`.
The CI command is silent on success. The batch returns `valid`, `invalid`
and `null` rows in order; see [batch contracts](#batch-pipelines) and the
[PyArrow recipe](../examples/cookbook/README.md#arrow-and-pyspark-keep-nulls-separate-from-errors).

For the same interactive workflow in an application, run these examples
from the repository root. Each inspects `F(1, `, navigates a local use,
explains and repairs the missing `RETURN`, then reacquires the cursor to
rename `x` to `amount`. A separate **library-only** transaction replaces
both numbers in `1 /*keep*/ + 2` using original coordinates. Rust uses
bytes; Python and TypeScript use UTF-16 code units. Inspect proposals
before accepting them in an application and discard stale cursors.

| Example | Run |
| --- | --- |
| [Rust](../crates/dax-editor/examples/editor.rs) | `cargo run --locked -p dax-editor --example editor` |
| [Python](../examples/editor.py) | `python examples/editor.py` with the [installed wheel](../examples/cookbook/README.md#python-names-and-comment-preserving-edits) |
| [TypeScript](../packages/dax-wasm/examples/editor.ts) | After the [WASM build](../packages/dax-wasm/README.md#build-and-measure), `node --experimental-strip-types packages/dax-wasm/examples/editor.ts` (Node 22.12+) |

## Select analysis products

`analyze` defaults to `diagnostics,refs,metrics`. `--select` **replaces**
that default. Combine groups and fields with commas or repeat the flag;
overlaps count once. Names are case sensitive. Empty or unknown names are
usage errors. `--help` lists the selectors accepted by this build.

| Group | Fields (also selectable separately) |
| --- | --- |
| `metrics` | `calls`, `max_call_depth`, `max_expression_depth`, `argument_slots`, `supplied`, `omitted`, `references`, `variables`, `max_scope_depth` |
| `dependencies` | `outputs`, `declarations`, `occurrences`, `edges`, `cycles`, `reachable`, `max_chain` |
| `fingerprint` | `l1`, `l2` |

Other fields: `diagnostics`, `refs`, `l1_canonical`, `l2_canonical`,
`literals`, `template`. Machine results use the field names above directly,
not group wrappers. `references` is a count; `refs` is the syntax inventory.
`occurrences` links uses to owners and optional targets. IDs are local to
one document; `edges[].sites` indexes `occurrences` from zero. A reachable
cycle makes `max_chain` null even for valid input.

```sh
daxparse analyze --json -e 'SUMX(Sales, Sales[Amount])'
daxparse analyze --format jsonl --select calls,l1 -e 'F(1)' -e 'F(2)'
daxparse analyze --query --select dependencies -e 'DEFINE VAR x=1 EVALUATE {x}'
daxparse analyze --select diagnostics,refs -e '[Sales] +'
```

One parse supplies syntax and [document-local analysis](analysis.md).
Metrics do not require scope resolution. Only `edges`, `cycles`, `reachable`
and `max_chain` need the graph. Selecting one field does not publish its
prerequisites. On empty or invalid input, selected diagnostics and `refs`
remain available (exit 0 by themselves). Metrics, dependencies and all
fingerprint products require the whole revision to validate. If blocked,
they are null and the command exits 1; other inputs still run.

### Structural fingerprints, literals and templates

`fingerprint` returns both 16-byte digests as 32 lowercase hex digits.
Use `--level l1` (normalized syntax), `--level l2` (parameterized syntax)
or `--level both` (default). `1` and `2` also work. `--canonical` adds
standard padded Base64 bytes for the selected levels. In `analyze`,
request `l1_canonical` or `l2_canonical` explicitly; neither selects the
digest for output. All requested keys and inspection products share a walk.
`fingerprintVersion` identifies the [fingerprint protocol](fingerprint-v1.md),
independently of `schemaVersion`. Limits or unsupported syntax yield
`fingerprintError` and no partial keys. Compare complete canonical bytes
at the same version, kind and level for exact structural equality. A digest
is probabilistic; neither comparison establishes semantic equivalence.

`literals` lists **all** literal occurrences in source order, including
protected `OutputName`, `SortDirection` and `Uncertain` roles with null
`slot`. `Value` slots start at zero. `span` and the optional callee `call`
span refer to the source; `argument` is zero-based including omissions.
`template` returns text plus `placeholders[slot]`, a span **in the template**
using the selected offset unit. In `ROW("Name", @P0 + 42)` the result is
`ROW("Name", @P0 + @p1)`: slot 0 maps to `@p1`, not `@p0`. Read the mapping
rather than searching for markers. The JSON `template` string preserves
all other text, including comments, line endings and the final newline.

```sh
daxparse analyze --json --select literals,template -e 'ROW("Name", @P0 + 42)'
```

These are inspection products, not anonymized or necessarily executable
DAX. They can reveal source text even without `--include-source`.

## Results

Human reports go to stdout, diagnostics to stderr. Output is uncolored,
including when `NO_COLOR` is set. `check --quiet` suppresses the human
report and DAX diagnostics, not operational errors.

- `tokens` shows parsed tokens including missing, skipped and EOF tokens.
- `tree` shows the node hierarchy. `--full` includes token and trivia
  spellings as JSON strings. Concatenate those leaves in display order
  to recover the decoded source, including comments and final newlines.
- `refs` preserves individual occurrences in source order. Local uses
  have a declaration span; ambiguous locals do not. Table, column and
  measure names are model candidates, never confirmed bindings. Functions
  and external parameters are labeled separately.

`--format json` (or `--json`) writes `{"schemaVersion":1,"results":[...]}`,
even for one document. `--format jsonl` writes one self-describing result
per line. Both use the [v1 JSON Schemas](schemas/daxparse-v1.schema.json)
(`$defs.envelope` and `$defs.result`). Consumers should tolerate additive
fields. Breaking changes require a new schema version; human layout is
not versioned. For example, `daxparse --json -e 1` returns:

```json
{"schemaVersion":1,"results":[{"schemaVersion":1,"command":"check","input":"<inline:1>","sourceKind":"Expression","offsetUnit":"utf16","status":"valid","valid":true,"diagnostics":[]}]}
```

Machine results include diagnostics unless omitted by `analyze --select`;
they are not duplicated on stderr.
Operational errors still use stderr. Raw text is omitted unless
`--include-source` adds `source`; `refs` always includes decoded names.
Only the requested product is present and empty collections are `[]`.
`declaration` and `qualifier` are `null` when absent. Recovery preserves
available syntax and references along with the `invalid` or `empty` status.

Structured `tree` always contains the real CST. Start at `nodes[root]`;
ordered children are zero-based `{node: i}` or `{token: i}` indices into
`nodes` or `tokens` within that tree. Node `fullSpan` includes outer
trivia. Tokens have a spelling span, state, and leading and trailing trivia.
Skipped trivia's `structure` indexes its `SkippedTokens` node. To recover
text with `--include-source`, visit ordinary children in order and slice
the source by each token's leading trivia, spelling and trailing trivia.
Do not also emit the contents of a skipped trivia's structure.

`--output PATH` writes a temporary sibling, then installs the completed
report atomically, including validation failures. Use `--overwrite` to
replace an existing file. Inputs, including aliases, cannot be replaced.
An invalid pattern, I/O or decoding failure leaves the destination unchanged. Stdout may
be partial on stream failure.

| Exit | Meaning |
|---|---|
| 0 | Success, including recovered inspection |
| 1 | `check` rejected input, a requested strict product was blocked, or `--deny-warnings` encountered a warning |
| 2 | Usage or option error |
| 3 | I/O, unmatched paths or decoding error |
| 4 | Library refused a correction or rename; no transformed text |
| 5 | Operational failure constructing a document |

Independent inputs continue even after malformed globs (exit 2) or
unmatched globs (exit 3); the highest applicable status wins. Warnings
retain their severity and do not change `valid` even with `--deny-warnings`.

## Batch pipelines

`--input-format` switches from one DAX document per input to one document
per record. Choose `jsonl` (UTF-8 objects, one per line), `arrow` (IPC
stream) or `arrow-file` (IPC file). Choose `--format` independently from
the same three formats; **batch output defaults to JSONL**. Without
`--input-format`, `--format jsonl` still reports whole documents. Neither
the path extension nor the input kind selects a format. Use the IPC stream
for pipes; `arrow-file` on stdin needs a temporary seekable copy on disk.
Named outputs use the same atomic install and alias checks as documents.

```sh
printf '%s\n' '{"id":9,"expr":"[A]","k":"Measure"}' '{"id":8,"expr":"EVALUATE Sales","k":"Query"}' > rows.jsonl
daxparse check --input-format jsonl --column expr --kind-column k --keep id rows.jsonl
daxparse analyze --input-format jsonl --column expr --kind-column k --keep-all \
  --select diagnostics,refs,calls,l2 --prefix a_ --format arrow rows.jsonl |
  daxparse fingerprint --input-format arrow --column expr --kind-column k \
    --keep id --format arrow-file --include-source --stats --output keys.arrow
daxparse template --input-format arrow-file --column source --kind-column source_kind --keep id keys.arrow
printf '%s\n' '{"dax":"1 +"}' '{"dax":null}' | daxparse tokens --input-format jsonl
```

`check`, `refs`, `analyze`, `fingerprint`, `literals` and `template` support
all nine combinations. `tokens` and `tree` require JSONL on both sides.
No inline `-e`, editor operations, aggregation, deduplication of rows or
storage writers. Pipe IPC to the consumer that owns storage.

### Records, identity and failures

`--column` names the nullable DAX string (default `dax`). Arrow accepts
`string`, `large_string` or `string_view`. Use one global `--kind` or
`--query`, or a distinct `--kind-column` with a recognized, non-null
string in **every** row. The default global kind is Expression. `row_index`
starts at zero and increases across batches and files in input order.

| Status | Meaning | `check` | Analytical extraction |
| --- | --- | --- | --- |
| `null` | Absent document, not parsed | 0 | 0 |
| `empty` | Empty or trivia only | 1 | 0 |
| `invalid` | DAX errors; recovered facts retained | 1 | 0 |
| `valid` | Valid DAX | 0 | 0 |

`--fail-on-invalid` makes empty and invalid rows fail extraction too.
`--deny-warnings` fails on warnings even if diagnostics aren't selected.
Both finish the report and return 1. Malformed JSON, blank records,
duplicate keys, missing columns, wrong types, unknown kinds, collisions,
schema drift or corrupt IPC stop the job (3) with an input and line or
batch/row location on stderr. Worker failure stops with 5. Discard stdout
on operational failure; it may contain partial results.

`--keep id,region` (repeatable) copies named input columns; `--keep-all`
copies all columns, **including the source**. Neither is implicit.
`--prefix result_` renames every generated field (including `row_index`)
but not kept columns or nested keys. A kept column and generated column
cannot have the same output name. `--include-source` adds `source`.

Arrow-to-Arrow preserves kept array types and field metadata. Duplicate
names in retained structs are errors. Arrow-to-JSONL
supports nulls, booleans, integers, finite floats, strings, lists and
structs; other non-null types fail rather than being stringified. JSON
numbers for passthrough must round-trip as 64-bit integers or binary64.
For JSONL-to-Arrow, the first input batch fixes kept names and types
recursively, including list items and struct fields. Objects must have
the same keys; use explicit null for missing data. Integers infer signed
64-bit (unsigned if needed), floating-point values infer double. No
integer/float promotion. All-null fields infer Null, except the declared
DAX string. For zero rows, explicitly kept DAX and kind columns are
strings. Missing, extra or incompatible kept fields fail; unselected
columns are ignored. Use a typed Arrow input for nullable data whose type
cannot be inferred from the first batch.

### Batch schemas

The [JSON Schemas](schemas/daxparse-v1.schema.json) include
`$defs.batchInput` (default column), `$defs.batchResult` (generated fields
before prefixing, without passthrough) and `$defs.batchStats`. A JSONL
result adds `row_index` to the document result. For absent documents
`status` is `"null"`; `valid`, requested facts and source are JSON null.

Arrow results use top-level columns, **not** serialized JSON. Either
Arrow endpoint requires UTF-16. Column names below are before prefixing:

| Column | Arrow type / contract |
| --- | --- |
| `row_index`, `source_kind`, optional `source` | uint64, string, nullable string |
| `status` | string, one of the four states above |
| `check` | `valid` bool, `error_count` and `warning_count` int32, `diagnostics` list of structs as in Python `validate_arrow` (null for absent rows) |
| `refs` | `extract_references_arrow` list of `{kind,name,qualifier,start,length}`, including recovered references |
| Selected analysis and fingerprint fields | the corresponding `analyze_arrow` child fields, including nested lists/structs, nullable int64 metrics and `start,length` UTF-16 ranges |

Selectors and command defaults are the same as for documents. Arrow
analysis fields follow first selection order after group expansion, with
status and any diagnostics first and derived fields and refs last. Diagnostics
are `{code,severity,start,length}` records. Analysis diagnostics for empty
or absent input are `[]` as in Python. `l1` and `l2` are fixed-size binary
(16 bytes); optional canonical bytes are binary. Fingerprint selections
include nullable `fingerprint_error`; `template` also selects `placeholders`.
Fingerprint field metadata carries `dax.spec`, `dax.version`, `dax.level`
and, for a global kind, `dax.source_kind`. For mixed kinds use the
`source_kind` column instead. Unavailable strict fields are null, successful
empty lists are `[]`, and unrequested products are absent.

### Throughput and memory

`--batch-size` bounds input rows processed at once (1–65536, default
1024); `--jobs` caps workers (1–64, default 4). Ordered slices of up to
256 rows share reusable parse buffers. There is no cross-batch work queue.
Allow memory for one decoded upstream IPC batch and dictionaries, one
input chunk and selected products, worker scratch and the largest record.
An IPC file also needs its block index; use streams for unbounded input.
`--stats` emits one stderr JSON object on completion with row/status and
warning counts, input bytes, elapsed seconds, rows/s, bytes/s, jobs and
batch size. It doesn't affect data on stdout.

Reproduce with a release build and `python crates/daxparse/tests/measure.py
target/release/daxparse` (requires `psutil`). On a Windows x64 development
host, 65,536 synthetic JSONL expressions to IPC, metrics + refs + L2 +
occurrences, median of three runs, RSS sampled every 5 ms:

| Jobs | Batch | Rows/s | Max sampled RSS (MiB) |
| ---: | ---: | ---: | ---: |
| 1 | 1024 | 91,135 | 7.5 |
| 2 | 1024 | 146,265 | 10.7 |
| 4 | 512 | 141,446 | 11.1 |
| 4 | 1024 | 197,331 | 16.5 |
| 4 | 4096 | 229,280 | 19.1 |

1024 rows supplied four slices without the larger chunk's memory cost.
With the same defaults, 524,288 rows reached 248,533 rows/s and 19.4 MiB
in one run. These are workload-specific measurements, not a memory limit.

### Release size, startup and output costs

Run from the repository root (append `.exe` on Windows):

```sh
cargo build --locked --release -p daxparse
uv run --no-project --with psutil==7.2.2 python crates/daxparse/tests/measure.py target/release/daxparse --costs
```

Windows x64, Ryzen 9 5950X, rustc 1.100.1, CPython 3.12: **7,990,784
bytes** for the release executable alone. Wall time from process launch
through exit with output discarded (one warm-up, median of 20 fresh
processes): `--help` 36.40 ms, quiet check of `1` 37.83 ms, recovered
`context` 43.88 ms, local `rename` 37.92 ms. These include OS process
costs, not just parsing. Use a library for each keystroke.

The [cost run](../crates/daxparse/tests/measure.py) repeats one synthetic
VAR with two calls and six references in 65,536 JSONL rows. Four workers,
1,024 rows per batch, stdout to a fresh temporary file, median `--stats`
rate of three runs, maximum 5 ms RSS sample across runs. Bytes count the
entire uncompressed result; storage and process overhead vary by host.

| Selection | Output | Rows/s | RSS (MiB) | Output bytes |
| --- | --- | ---: | ---: | ---: |
| `calls` | IPC stream | 576,287 | 8.4 | 2,670,920 |
| `calls` | JSONL | 413,689 | 8.5 | 10,671,258 |
| `metrics,refs,l2,occurrences` | IPC stream | 225,011 | 16.0 | 50,251,720 |
| `metrics,refs,l2,occurrences` | JSONL | 78,144 | 10.4 | 127,915,162 |

### Distribution prerequisites

Standalone GitHub Release binaries for Windows, Linux and macOS are
intended for 0.4, not installed by the library packages. Before shipping,
maintainers still need to choose targets and minimum runtimes, build and
smoke-test each artifact on its target, package binaries with licenses and
checksums, and authorize the release workflow, tag and publication. Those
steps are separate from this source installation.

## Verify a source build

```sh
cargo test --locked -p daxparse
cargo build --locked -p daxparse
pwsh -File crates/daxparse/tests/schema.ps1 -Binary target/debug/daxparse
# With PyArrow and this checkout's dax_parse extension installed:
python crates/daxparse/tests/interop.py target/debug/daxparse
```

The schema check uses PowerShell 7.4+ and the built binary (append `.exe`
on Windows). It checks JSON and JSONL for each command, including recovery,
and rejects malformed coordinates, digests, canonical bytes, mappings and
partial products.
