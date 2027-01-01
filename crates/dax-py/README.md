# dax-parse

Parse, validate, analyze, format and rewrite Data Analysis Expressions (DAX)
in Python, without a running Power BI instance. This library preserves comments
and whitespace. It does not evaluate formulas or resolve names against a model.
The core parsing engine was ported to Rust from the C# project
[tenfingerseddy/dax-parser](https://github.com/tenfingerseddy/dax-parser).

## Install

Use standard CPython 3.9+ on Linux x86-64 (glibc 2.28+), macOS 11+ (Apple
silicon) or Windows x64. The `cp39-abi3` wheels need no Rust compiler.
There is no source distribution on PyPI, or wheel for musl, Intel Macs,
PyPy or free-threaded Python.

For a version **published on PyPI**, install `dax-parse` in a virtual
environment with either pip or uv. Import it as `dax_parse`. Scalar
operations need no PyArrow; choose the `arrow` extra for columns.

```sh
python -m pip install dax-parse
# or
uv pip install dax-parse
```

```sh
python -m pip install "dax-parse[arrow]"
# or
uv pip install "dax-parse[arrow]"
```

**Before the first PyPI publication and for v0.6.0**, use
[GitHub Releases](https://github.com/savoy9/DaxParse-RS/releases).
[Verify the downloads](https://github.com/savoy9/DaxParse-RS/blob/main/docs/releases.md),
then install one matching wheel with `uv pip install` or `python -m pip install`
(shown for v0.6.0):

```sh
# Linux
uv pip install ./dax_parse-0.6.0-cp39-abi3-manylinux_2_28_x86_64.whl
# macOS
uv pip install ./dax_parse-0.6.0-cp39-abi3-macosx_11_0_arm64.whl
# Windows
uv pip install ./dax_parse-0.6.0-cp39-abi3-win_amd64.whl
```

## Check and format a query

Check and [format DAX](https://github.com/savoy9/DaxParse-RS/blob/main/docs/api.md#format-dax)
locally without PyArrow:

```python
import dax_parse as dax

assert dax.validate("EVALUATE { T.INV.2T(0.5, 10) }", "Query")["valid"]
assert not dax.validate("SUM(")["valid"]
assert dax.format("sum(T[C])", known_functions=["SUM"]) == "SUM ( T[C] )"
```

## Rewrite references and process Arrow columns

Install the `arrow` extra or a Spark-compatible PyArrow (16+) on every
worker for batches. Match the wheel to each worker's OS, architecture and libc.

```python
import dax_parse as dax
import pyarrow as pa

source = "SUM('Sales'[Amount]) + /* keep */ [Tax]"
ref = dax.extract_references(source)[-1]
updated = dax.apply_edits(source, [(ref["start"], ref["length"], "[VAT]")])
assert dax.validate(updated)["valid"]
values = pa.array([source, None])
assert dax.rename_references_arrow(values, "Measure", "Tax", "VAT")[0].as_py() == updated
```

For [local analysis](https://github.com/savoy9/DaxParse-RS/blob/main/docs/analysis.md), use
`dax.Document(source).analysis()` or `dax.analyze_arrow(values, ["calls", "edges"])`.
The analysis column reports null inputs via `status="null"` rather than
nulling the parent struct; it has no scalar one-shot alias.

In source builds, pass `catalog=[("Sales", "Amount", "Column")]` to
`analysis.occurrences()` or `analyze_arrow` with `occurrences` selected.
Candidates compare names, not model bindings. Supply `home_table="Sales"` to
include that table's columns for bare names. See **Field-list candidates
(Python source builds)** in the [analysis guide](https://github.com/savoy9/DaxParse-RS/blob/main/docs/analysis.md).

For [workload grouping](https://github.com/savoy9/DaxParse-RS/blob/main/docs/analysis.md#fingerprints-in-python-typescript-and-arrow),
use `dax.Document(source).analysis().fingerprints(["l2"])` or
`dax.analyze_arrow(values, ["l2"])` for the expressions above.
The [runnable example](https://github.com/savoy9/DaxParse-RS/blob/main/examples/fingerprints.py) includes local PySpark.

**New in v0.6.0:** request
[`masked_text`](https://github.com/savoy9/DaxParse-RS/blob/main/docs/analysis.md#masked-display-text-arrow-only) in
`analyze_arrow` for display without literal values or comments.
This is not anonymization: identifiers,
diagnostics and other fields can still reveal sensitive data.

`validate_arrow`, `extract_references_arrow`, `strip_comments_arrow` and
`rename_references_arrow` take **one string column**, not an entire table.
They use checked, zero-copy Arrow C Data import and export newly built result
buffers without copying. If undefined payloads under nulls prevent checked
import, the wrapper normalizes those slots with Arrow kernels and retries.
Outputs do not retain the input buffers. The native loop runs without the GIL.
Starting at 4,096 rows, a chunk can use multiple CPU threads, bounded by
available parallelism and at least 2,048 rows per worker on average. Each
worker reuses its own parse and rewrite storage. Stripping and renaming run
serially when the estimated output exceeds 64 MiB, even for `large_string`.
The estimate uses logical input bytes, multiplied by the quoted replacement
length for renames. Each output string builder initially reserves at most
4 MiB for values. These bounds limit speculative work after an early failure
without limiting the size of a successful result. Results and errors follow
input order; internal splits do not change stream chunk boundaries. On Linux,
use `taskset -c 10 python bench.py` (choose an available CPU) to measure
single-thread throughput alongside `python bench.py`. Capsule exchange and Arrow
validation happen while attached to Python. Supply conforming Arrow producers
and do not mutate buffers in use.
`__arrow_c_array__` returns a PyArrow array result; `__arrow_c_stream__`
column inputs are collected as a `ChunkedArray` and processed chunk by chunk.
For unbounded input, submit individual record batches instead. Null rows stay
null, distinct from empty strings. Text outputs retain `string`/`large_string`
width; `string_view` produces `string`. Nested strings and list offsets are
32-bit; split very large batches. Each DAX source must fit in 32-bit bytes.

The scalar counterparts omit `_arrow`. `source_kind` defaults to `Expression`
and accepts the [13 core names](https://github.com/savoy9/DaxParse-RS/blob/main/docs/v1.0.1-spec.md), case-insensitively.
`validate` returns `valid`, `error_count`, `warning_count` and `diagnostics`
(code, severity, start, length). Warnings alone do not invalidate a row.
`extract_references` returns syntax-only candidates with kind, decoded name,
optional qualifier and span, even on recoverable input. Validate first to
avoid partial results; syntax cannot establish model lineage. Both results use native nested structs/lists in Arrow and
dicts/lists in Python.

Spans and `apply_edits` triples use zero-based **UTF-16 units**, not Python
indices. Overlaps, split surrogate pairs and invalid bounds fail. Equal-position
insertions preserve input order. `quote_table_name`, `quote_bracketed_name`
and `quote_string_literal` escape delimiters. `strip_comments` inserts no
whitespace and fails on lexer limits or if deletion would change tokens
(for example, `VAR/**/x` becoming `VARx`). `rename_references` matches decoded
names with ASCII case folding. `Table` includes column qualifiers, `Column`
can be restricted with `qualifier=`, and `Measure` means an unqualified
bracketed reference. Definitions, comments, strings and variables are not
renamed. Renames that conflict with query-local table, column or measure
definitions (including host tables and columns of local tables) are rejected
rather than changing only uses. The renamer also rejects a standalone table
rename that would bind to a visible variable or parameter. Bare function arguments may be enum values,
not tables. The renamer rejects common ambiguous words such as `MONTH`,
`CURRENCY` and `ASC`; quote table names to distinguish them. These guards
are not a complete function catalog or model binding.
Invalid syntax before or after renaming raises `ValueError`;
transformation failures abort the batch and identify the zero-based row in
its chunk.

## Diagnostic details

`format_diagnostics` adds English messages and one-based start and exclusive
end positions to existing diagnostics, in order, without reparsing. Pass the
**same source revision** you validated. For Arrow, materialize just the row
you want to display with `summary[i].as_py()["diagnostics"]`; the compact
column schema does not change. `diagnostic_catalog()` returns a fresh list
of all 47 defaults with `code`, `severity` and `message`.

```python
import dax_parse as dax

source = "VAR Revenue = SUM(Sales[Amount])\r\nDIVIDE(Revenue, [Orders])"
raw = dax.validate(source)["diagnostics"]
details = dax.format_diagnostics(source, raw, include_excerpt=True)
print(next(d["message"] for d in details if d["code"] == "DAXP1080"))
# RETURN expected after the variable declarations.
```

`line`, `column`, `end_line` and `end_column` count CRLF as one break.
Columns, offsets and lengths use UTF-16 units, not Python indices. `excerpt`
is `None` by default. When enabled, its `start` is absolute and its
`highlight` span is zero-based relative to its `text`. A zero-length
highlight marks an insertion point, including at EOF. The unmodified text
can span lines: up to 40 units before the start and 120 from the start
(at most 40 after the end), without splitting a surrogate pair. Only the
highlight is clipped, never the original `start` and `length`. Invalid
spans and unknown code/severity pairs raise `ValueError`.

## PySpark

Install the wheel in the executor environment, not as a zipped `--py-files`
dependency. `mapInArrow` takes an iterator of PyArrow record batches:

```python
def check_batches(batches):
    import dax_parse as dax
    import pyarrow as pa

    for batch in batches:
        report = dax.validate_arrow(batch.column("formula"))
        yield pa.record_batch(
            [batch.column("id"), report.field("valid"), report.field("error_count")],
            names=["id", "valid", "errors"],
        )

checked = df.select("id", "formula").mapInArrow(
    check_batches, "id long, valid boolean, errors int"
)
```

For a vectorized Arrow UDF on Spark 4.1+:

```python
import pyarrow as pa
from pyspark.sql.functions import arrow_udf

@arrow_udf("boolean")
def valid_dax(formulas: pa.Array) -> pa.Array:
    import dax_parse as dax
    return dax.validate_arrow(formulas).field("valid")

checked = df.withColumn("valid", valid_dax("formula"))
```

## Build from a checkout

To build and test from `crates/dax-py` with Rust and `uv`, use a fresh
output directory and environment. For example, on Linux:

```sh
uv venv --python 3.13
source .venv/bin/activate
uvx --from maturin==1.12.6 maturin build --release --locked -i python --out ../../target/wheels
uv pip install ../../target/wheels/dax_parse-*.whl 'pyarrow>=16' 'pytest>=8'
python -m pytest -q tests
python bench.py
```

Maturin sets `PYO3_BUILD_EXTENSION_MODULE` only for wheel builds.
For `cargo test --workspace`, use a Python with development libraries,
e.g. `PYO3_PYTHON=$(which python)` in the activated uv environment.
