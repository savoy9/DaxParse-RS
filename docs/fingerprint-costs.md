# Selecting fingerprint outputs

Keep the [existing selectors](analysis.md#structural-fingerprints). For
probabilistic workload grouping, ask for **L2 only**. If normalized variants
also matter, request **both digests together**. Keep canonical streams,
templates and inventory independently opt-in. No new interface, parse mode
or execution planner. These measurements are synthetic, not capacity targets.

## Inputs and weighting

The [generator](../tools/bench/fingerprints.py) uses no external data or
randomness. Report short Measure and Expression roots separately; they
are not tiny Queries. The two invented mixes count **executions**, not
characters or unique texts. Each weight applies to the interval above the
previous upper edge through the indicated inclusive upper edge in UTF-16
code units. Stress and rejection have zero weight.

| Upper edge | Tested length | Spread | Peak |
| ---: | ---: | ---: | ---: |
| 256 | 192 | 7 | 3 |
| 512 | 384 | 9 | 6 |
| 1,024 | 768 | 12 | 44 |
| 2,048 | 1,536 | 19 | 9 |
| 4,096 | 3,072 | 17 | 5 |
| 8,192 | 6,144 | 5 | 2 |
| 16,384 | 12,288 | 1 | 1 |

Each `EVALUATE FILTER` has one predicate block per 192 units. In each
bin give equal weight to the four `filter_P_N` cells. `P` is 48 or 96
units of string tokens per block (including delimiters); `N` is one or six
`IN` slots per block. Vary identifier widths to hold total length, number
of references and operators fixed. Each string includes a non-BMP scalar.
This isolates slot count from literal share, not from the cost of processing
names instead of literals. Arrow runs each cell with one repeated capture
and again with 128 distinct texts (change three digits in the first slot).
Both process all 128 rows; neither implicitly deduplicates. One length per
bin and one query family cannot model every syntax mix.

To reweight locally, take each cell's median ns/row, average the four
cells within each bin, then average bins with your own execution weights.
Use `1e9 / mean_ns` and `1e9 * mean_length / mean_ns`, not an average of
rates. Keep capture regimes separate or mix their **times**. Reweight
bytes/row the same way. Do not average p95s to infer tail latency.

## Results and decision

Per-cell data: [native](fingerprint-costs/native.csv), [Arrow](fingerprint-costs/arrow.csv)
and [Arrow allocation profile](fingerprint-costs/alloc.csv). Join the latter
two on the first six columns by **name**, not row position. The following
are weighted estimates from those medians. Rates are executions/s and
millions of UTF-16 units/s. Arrow here has 128 distinct captures.

| Operation | Spread us | exec/s | M units/s | Peak us | exec/s | M units/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Validate | 3.45 | 289,654 | 573 | 2.28 | 437,869 | 566 |
| Parse | 4.55 | 219,937 | 435 | 3.05 | 328,308 | 424 |
| Open | 4.93 | 202,693 | 401 | 3.42 | 292,246 | 378 |
| Force scope on retained syntax | 7.63 | 131,131 | 259 | 5.03 | 198,901 | 257 |
| Retained L1 | 8.62 | 116,070 | 230 | 5.73 | 174,578 | 226 |
| Retained L2 | 8.21 | 121,773 | 241 | 5.47 | 182,975 | 236 |
| Retained both | 11.53 | 86,729 | 172 | 7.76 | 128,892 | 167 |
| Open + L1 | 13.92 | 71,843 | 142 | 9.45 | 105,824 | 137 |
| Open + L2 | 13.57 | 73,673 | 146 | 9.23 | 108,286 | 140 |
| Open + both | 16.83 | 59,429 | 118 | 11.40 | 87,711 | 113 |
| Open + both canonical | 20.86 | 47,947 | 95 | 14.04 | 71,231 | 92 |
| Arrow L1 | 14.01 | 71,382 | 141 | 9.57 | 104,496 | 135 |
| Arrow L2 | 13.89 | 72,007 | 142 | 9.46 | 105,678 | 137 |
| Arrow both | 16.55 | 60,427 | 119 | 11.41 | 87,647 | 113 |
| Arrow two calls | 28.24 | 35,409 | 70 | 19.60 | 51,032 | 66 |
| Arrow all six fields | 31.34 | 31,903 | 63 | 22.02 | 45,411 | 59 |
| Arrow six calls | 90.12 | 11,097 | 22 | 62.16 | 16,086 | 21 |

**Compute only requested levels.** Treat a roughly 10% throughput difference
as a reason to investigate, not a gate. Rather than assume the second hash
is free, compare one stream against both on exactly the same syntax. Asking
for just L1 or L2 improves open-plus-key throughput by more than 10% in
all 28 matched cells; in Arrow, 56/56 and 55/56 cells respectively. The
single-level advantage persists on retained syntax: the walk is shared,
but the second stream still hashes every common fragment, and L2 needs
role classification. Conversely, when both are needed, sharing the walk
beats two requests. The repeated-capture Arrow control gives the same
decision: spread/peak L2 14.15/9.66 us, both 16.71/11.38, separate
29.02/19.67. Small differences between capture regimes are not evidence
of a cache.

One 12,288-unit `filter_96_6` median was anomalous: retained both took
141.0 us versus 100.8 us including both canonical streams. Three isolated
repeats (feed just the last `filter_96_6` line to `--stdin`) gave 78.6,
77.1 and 78.1 us for both digests. The tables retain the original sample.
Even without this cell, either single level clears the investigation
threshold in every other native cell. Do not infer a canonical speedup.

**Keep optional products separate even where time is close.** Example:
768 units, 24 slots, 96 literal units/block, 128 distinct rows. Arrow
latencies are us/row. Memory columns show **per row / per batch**, rounded
for row values. IPC is output only.

| Request | p50 / p95 | Allocation calls | Requested bytes | Buffer bytes | IPC bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| L2 | 6.73 / 8.06 | 2.6 / 333 | 671 / 85,931 | 33 / 4,260 | 44 / 5,672 |
| Both | 7.91 / 8.98 | 3.0 / 381 | 835 / 106,924 | 49 / 6,308 | 62 / 7,992 |
| Two calls | 13.97 / 18.28 | 5.2 / 666 | 1,343 / 171,862 | 67 / 8,520 | 89 / 11,344 |
| L2 + its canonical | 7.87 / 11.66 | 11.0 / 1,414 | 4,821 / 617,095 | 1,053 / 134,824 | 1,067 / 136,536 |
| L2 + template | 8.30 / 10.42 | 13.1 / 1,683 | 4,466 / 571,624 | 895 / 114,604 | 913 / 116,872 |
| L2 + inventory | 11.33 / 14.43 | 62.1 / 7,954 | 14,226 / 1,820,894 | 3,140 / 401,856 | 3,164 / 404,928 |
| All | 16.36 / 19.61 | 90.9 / 11,637 | 30,568 / 3,912,724 | 6,586 / 842,960 | 6,623 / 847,752 |

Adding a template instead of another digest costs similar time here but
over 18 times the buffer space. Inventory alone with L2 transfers over
71 times the L2-only stream. Keep the existing template-to-placeholder
mapping together; a marker without its position is ambiguous. No evidence
requires switches within a literal record. Deduplicate exact captures by
kind and parse configuration outside the analyzer, join results back to
every event, and inspect representatives separately. For exact grouping,
verify all candidate matches with complete canonical bytes in the same
version, level and source kind. See the [worked example](../examples/fingerprints.py).

**Short and stress controls.** Single shapes, not weighted. Native
**Retained L2** reuses a warmed analysis and excludes parsing. Native
**Open + L2** and **Arrow L2** both include parsing. Latencies in us/row,
p50 / p95.

| Shape | UTF-16 | Slots | Retained L2 | Open + L2 | Arrow L2 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Expression | 3 | 2 | 0.20 / 0.20 | 0.44 / 0.48 | 0.51 / 0.67 |
| Measure with VAR | 29 | 1 | 0.60 / 0.63 | 1.83 / 1.90 | 1.97 / 4.59 |
| Nested VAR | 1,115 | 65 | 16.78 / 17.03 | 41.62 / 44.49 | 43.49 / 45.62 |
| 64 evaluations | 1,664 | 64 | 14.65 / 15.35 | 25.20 / 28.52 | 23.91 / 31.44 |
| TREATAS | 262,168 | 32,768 | 1,357 / 1,687 | 4,181 / 4,883 | 2,704 / 2,975 |

At 768 units retained L2 takes 3.03 and 3.70 us for 4 and 24 slots
at the lower literal share; 2.99 and 3.78 at the higher share. Length
alone is a poor predictor. The giant repeated list retains every numbered
slot and marker. It needs zero retained L2 allocations versus 3,375,104
live heap bytes for L2 with both inspection products. Two Arrow rows
occupy 87 bytes for L2 versus 10,611,687 for all products. The digest
path has no canonical buffers or inspection columns. This does **not**
mean no scratch memory: warmed Measure L2 requests 192 bytes for lexical
ordinals, and at 6,144/12,288 units filter traversals spill beyond the
inline stack (1,984/8,128 transient bytes for either or both levels).

The missing final parenthesis, malformed second evaluation and 300-deep
second evaluation cost 1,677 / 1,908, 8.11 / 8.75 and 19.68 / 20.70 us
respectively in Arrow L2. All products are null on these invalid rows;
only the depth limit reports `LimitExceeded`. No prefix key is emitted.

**Existing fast paths.** Pre-feature `2fdcb7a` versus `27fca64` (this
study changes no product code). The parser sources and standalone release
executables were byte-identical. Median current/baseline time deltas over
32 process pairs, alternating order and discarding the first pass:

| Source | Parse ns before / after (paired delta) | Validate ns before / after (paired delta) |
| --- | ---: | ---: |
| Short expression | 118 / 119 (+0.80%) | 78 / 77 (0.00%) |
| 100 evaluations | 11,577 / 11,558 (-0.83%) | 8,328.5 / 8,336 (+0.21%) |

No paired signal around 2% to investigate. All warmed `parse_into` and
`validate_into` calls in the native corpus had zero allocations. These
controls test the existing paths, not the cost of opening a document.

**Spark is not Arrow throughput.** One local partition, cached 2,048-row
input cycling the four 768-unit cells; 16 batches of 128. Collect binary
L2 keys and one elapsed counter per batch. After two warmups, 21 actions
gave p50 / p95 of 130.58 / 159.38 ms wall, 13.39 / 16.71 ms summed
worker `analyze_arrow`, and 115.76 / 144.88 ms other time. The last is
the per-action residual (I/O, serialization, casts, scheduling and driver
collection), **not** a wire-only measurement. Percentiles need not add.
This microbenchmark excludes deduplication and joins; run the separate
four-event acceptance example for those.

## Measurement boundaries

* Native: [Rust driver](../tools/bench/examples/fingerprint.rs), UTF-8
  source. `validate` and `parse` reuse separate warmed arenas. `open`
  copies, parses and checks a fresh owned document. `scope` checks a fresh
  analysis over retained syntax and forces occurrences, not the dependency
  graph. It is a comparator, **not** an additive stage: many inputs need
  no scope resolution. `retained_*` reuses warmed analysis. `combined_*`
  includes fresh open, any lazy scopes and the requested keys. Canonical
  includes its digest. Timings include dropping results.
* Each CSV latency is per execution: nearest-rank p50 and p95 of **21 batch
  means**, not single-row percentiles. Native repetitions per batch are
  `clamp(floor(80000 / units), 1, 10000)`. The existing allocator counter
  measures a separate warmed call: requests, cumulative requested bytes,
  and net live heap increase while holding its result. Excludes stack,
  preexisting document/cache/arena and borrowed bytes; zero live heap does
  not mean zero payload (16 inline digest bytes per selected level).
* Arrow: prebuilt `pa.string()` array, 128 rows (two for the giant list
  and its truncation). Warm every projection and reverse timing order on
  alternate batches. `separate` runs L1 then L2; `separate_all` makes six
  one-field calls. Compare every returned field against a combined request
  before timing. Include status, diagnostics, error and implied marker
  spans. Count exposed Arrow buffer bytes via `get_total_buffer_size()` and
  uncompressed IPC stream bytes including schema, metadata and framing
  via `MockOutputStream`, summing separate reports. Neither is peak RSS
  or allocator capacity. IPC is measured **outside** analysis timing.
* Allocation profiling runs in a different process. Memray counts positive
  size allocation records and requested bytes for one warmed Arrow batch
  including the binding, not just fingerprinting. It sees native allocator
  requests, not individual objects served by Python pools; not directly
  comparable to Rust's allocator counter. Divide batch totals by rows for
  amortized costs.

## Reproduction

Shared Ryzen 9 5950X, x86-64 Ubuntu 24.04.3 under WSL2, rustc 1.100.1,
CPython 3.12.3, PyArrow 20.0.0, Memray 1.21.0, PySpark 4.0.1, pandas 2.3.3
and Temurin 17.0.21.1. Native and Arrow runs pinned to logical CPU 6, one
timing process at a time after builds. Spark is separate and unpinned.
Use an idle CPU available on your machine. From the repository root in
Bash, with `uv`, `maturin`, the configured package index and a full Java 17
runtime (`JAVA_HOME`):

```bash
set -eu
d=$(mktemp -d)
export CARGO_TARGET_DIR="$d/build"
uv venv --python /usr/bin/python3 "$d/venv"
source "$d/venv/bin/activate"
uv pip install pyarrow==20.0.0 memray==1.21.0 pyspark==4.0.1 pandas==2.3.3 pytest
maturin build -m crates/dax-py/Cargo.toml --locked --release -j 2 -i python --out "$d/wheels"
uv pip install --no-index "$d"/wheels/*.whl
cargo build --locked -j 2 --release -p dax-bench --example fingerprint
b="$PWD/tools/bench/fingerprints.py"
python "$b" inputs > "$d/inputs.tsv"
taskset -c 6 "$d/build/release/examples/fingerprint" --stdin < "$d/inputs.tsv" > "$d/native.csv"
taskset -c 6 python "$b" arrow > "$d/arrow.csv"
taskset -c 6 python "$b" allocations > "$d/alloc.csv"
python "$b" summary "$d/native.csv"
python "$b" summary "$d/arrow.csv"
export PYSPARK_PYTHON="$d/venv/bin/python" SPARK_LOCAL_IP=127.0.0.1
example="$PWD/examples/fingerprints.py"
(cd "$d"; python "$b" spark > spark.csv; python "$example" --spark)
```

For the paired fast-path control, archive the pre-fingerprint revision
and the revision under test without switching checkouts. Build the same
standalone driver against each locked release `dax-core`:

```bash
for rev in 2fdcb7a98d0ebcb9543d40709363d733ac7d6c8b HEAD; do
    mkdir "$d/$rev"
    git archive "$rev" Cargo.toml Cargo.lock crates tools | tar xf - -C "$d/$rev"
    (cd "$d/$rev"; unset CARGO_TARGET_DIR
     cargo build --locked -j 2 --release --manifest-path crates/dax-core/Cargo.toml
     rustc --edition=2024 -C opt-level=3 -C codegen-units=1 -C lto=thin \
       tools/bench/paired.rs --extern dax_core=target/release/libdax_core.rlib -o paired)
done
taskset -c 6 python "$b" paired "$d/2fdcb7a98d0ebcb9543d40709363d733ac7d6c8b/paired" "$d/HEAD/paired"
```
