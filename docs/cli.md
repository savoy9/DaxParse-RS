# daxparse: validation and syntax inspection

Build from this checkout with `cargo install --locked --path crates/daxparse`,
or replace `daxparse` below with `cargo run --locked -p daxparse --`.
This is the 0.4 source-build interface, not a published package.

```sh
daxparse -e 'SUM(Sales[Amount])'
daxparse check --query -e 'EVALUATE Sales'
daxparse tokens --format jsonl -e '1 + 2' -e 'F(1'
daxparse tree --full -e '1 /*note*/ + 2'
daxparse refs --json -e 'VAR x = [A] RETURN x + Sales[Amount]'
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

Machine results include diagnostics, not duplicate stderr messages.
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
| 1 | `check` found empty, trivia-only or invalid input, or `--deny-warnings` encountered a warning |
| 2 | Usage or option error |
| 3 | I/O, unmatched paths or decoding error |
| 5 | Operational failure constructing a document |

Independent inputs continue even after malformed globs (exit 2) or
unmatched globs (exit 3); the highest applicable status wins. Warnings
retain their severity and do not change `valid` even with `--deny-warnings`.

## Verify a source build

```sh
cargo test --locked -p daxparse
cargo build --locked -p daxparse
pwsh -File crates/daxparse/tests/schema.ps1 -Binary target/debug/daxparse
```

The schema check uses PowerShell 7.4+ and the built binary (append `.exe`
on Windows). It checks JSON and JSONL for each command, including recovery,
and verifies rejection of an invalid offset unit.
