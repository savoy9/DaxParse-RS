"""Matched Arrow input/output benchmark; run against an installed release wheel."""

import math
import platform
from time import perf_counter_ns

import pyarrow as pa

import dax_parse as dax

SOURCES = (
    "/* a */ SUM('Sales'[Amount]) + [Tax]",
    "VAR x = [Tax] RETURN x * 1.2 // note",
    "IF([Tax] > 0, [Tax], 0)",
    "[Tax] + SUMX(Items, Items[Cost] * Items[Qty])",
    "DIVIDE([Tax], [Revenue], 0) -- ratio",
    "/* 😀 */ [Tax]",
)
OPERATIONS = (
    ("validate", dax.validate_arrow, dax.validate, ()),
    ("references", dax.extract_references_arrow, dax.extract_references, ()),
    ("strip", dax.strip_comments_arrow, dax.strip_comments, ()),
    ("rename", dax.rename_references_arrow, dax.rename_references, ("Measure", "Tax", "VAT")),
)


def measure(size, name, batch, scalar, args):
    column = pa.array([SOURCES[i % len(SOURCES)] for i in range(size)], type=pa.string())
    byte_count = len(column.buffers()[2])
    expected = batch(column, *args)
    expected.validate(full=True)

    def loop():
        return pa.array([scalar(item.as_py(), *args) for item in column], type=expected.type)

    def vector():
        return batch(column, *args)

    if not expected.equals(loop()):
        raise ValueError(f"{name}: batch and scalar results differ")
    timings = {"arrow": [], "loop": []}
    paths = [("arrow", vector), ("loop", loop)]
    for _ in range(21):
        for key, run in paths:
            start = perf_counter_ns()
            result = run()
            timings[key].append((perf_counter_ns() - start) / 1e6)
            del result
        paths.reverse()
    for key, samples in timings.items():
        samples.sort()
        median = samples[len(samples) // 2]
        p95 = samples[math.ceil(len(samples) * 0.95) - 1]
        print(f"{name},{size},{byte_count},{key},{size * 1000 / median:.0f},"
              f"{byte_count / (median * 1000):.2f},{median:.3f},{p95:.3f}", flush=True)


if __name__ == "__main__":
    print(f"CPython {platform.python_version()}, PyArrow {pa.__version__}")
    print("operation,rows,input_bytes,path,rows/s,MB/s,p50_ms,p95_ms")
    for count in (10_000, 100_000):
        for operation in OPERATIONS:
            measure(count, *operation)
