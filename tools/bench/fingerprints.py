"""Synthetic workloads for the native fingerprint example and installed release wheel."""

import csv
import statistics
import subprocess
import sys
import tempfile
from collections import defaultdict
from pathlib import Path
from time import perf_counter_ns

import dax_parse as dax
import pyarrow as pa


EDGES = (256, 512, 1024, 2048, 4096, 8192, 16384)
MIXES = {"spread": (7, 9, 12, 19, 17, 5, 1), "peak": (3, 6, 44, 9, 5, 2, 1)}
REJECTED = {"truncated", "malformed", "limit"}
ALL = ["l1", "l2", "l1_canonical", "l2_canonical", "template", "literals"]
REQUESTS = {
    "l1": [["l1"]],
    "l2": [["l2"]],
    "both": [["l1", "l2"]],
    "separate": [["l1"], ["l2"]],
    "l2_canonical": [["l2", "l2_canonical"]],
    "l2_template": [["l2", "template"]],
    "l2_inventory": [["l2", "literals"]],
    "all": [ALL],
    "separate_all": [[field] for field in ALL],
}


def units(text):
    return len(text.encode("utf-16-le")) // 2


def query(blocks, payload, count):
    # Hold the number of predicates and references fixed. Trade literal width
    # for identifier width, not comments, extra operators or another parse tree.
    prefix = "EVALUATE FILTER(T,"
    parts = []
    for i in range(blocks):
        literal = '"😀000' + "x" * (payload // count - 7) + '"'
        values = ",".join([literal] * count)
        membership = f"T[K{i}] IN {{{values}}} && "
        comparison = "T[{}]>[{}] && T[{}]<[{}]"
        size = 192 - (len(prefix) + 1 if not i else 4)
        spare = size - units(membership + comparison.format("", "", "", ""))
        names = [char * (spare // 4 + (j < spare % 4)) for j, char in enumerate("ABCD")]
        parts.append(membership + comparison.format(*names))
    text = prefix + " && ".join(parts) + ")"
    assert units(text) == blocks * 192
    return text


def corpus():
    yield "measure", 1, "VAR x=SUM(T[C]) RETURN x*1.25"
    yield "expression", 2, "1+2"
    for edge in EDGES:
        blocks = edge // 256
        for payload in (48, 96):
            for count in (1, 6):
                yield f"filter_{payload}_{count}", blocks * count, query(blocks, payload, count)
    yield "nested", 65, "EVALUATE {VAR v=1 RETURN " + "VAR v=v+1 RETURN " * 64 + "v}"
    yield "multi", 64, "EVALUATE {1} ORDER BY [K] " * 64
    text = 'EVALUATE TREATAS({' + ",".join(['"😀abc"'] * 32768) + "},T[K])"
    yield "list", 32768, text
    yield "truncated", 0, text[:-1]
    yield "malformed", 0, query(8, 48, 6) + " EVALUATE {#}"
    yield "limit", 0, "EVALUATE {1} EVALUATE {" + "(" * 300 + "2" + ")" * 300 + "}"


def inputs():
    for shape, slots, text in corpus():
        print(shape, slots, text, sep="\t")


def paired(before, current):
    # tools/bench/paired.rs emits two passes per operation; discard the first.
    samples = []
    for i in range(32):
        order = [before, current] if i % 2 == 0 else [current, before]
        pair = [list(map(int, subprocess.check_output([exe]).split()))[1::2] for exe in order]
        samples.append(pair[::-1] if i % 2 else pair)
    print("operation,before_ns,current_ns,paired_delta_pct")
    for j, name in enumerate(("expr_parse", "expr_validate", "expr_refs",
                              "query_parse", "query_validate", "query_refs")):
        a, b = zip(*[(x[j], y[j]) for x, y in samples])
        delta = statistics.median(100 * (y / x - 1) for x, y in zip(a, b))
        print(f"{name},{statistics.median(a)},{statistics.median(b)},{delta:.2f}")


def analyze(column, kind, requests):
    return [dax.analyze_arrow(column, fields, kind) for fields in requests]


def check(reports, reference, shape, slots):
    for report in reports:
        report.validate(full=True)
        for name in report.type.names:
            assert report.field(name).equals(reference.field(name)), (shape, name)
    rejected = shape in REJECTED
    assert set(reference.field("status").to_pylist()) == {"invalid" if rejected else "valid"}
    error = "LimitExceeded" if shape == "limit" else None
    assert set(reference.field("fingerprint_error").to_pylist()) == {error}
    for name in [*ALL, "placeholders"]:
        assert reference.field(name).null_count == (len(reference) if rejected else 0)
    if not rejected:
        assert reference.field("placeholders").value_lengths()[0].as_py() == slots
        numbered = reference.field("literals")[0].values.field("slot").drop_null().to_pylist()
        assert numbered == list(range(slots))


def storage(report):
    batch = pa.record_batch([report], names=["report"])
    sink = pa.MockOutputStream()
    with pa.ipc.new_stream(sink, batch.schema) as writer:
        writer.write_batch(batch)
    return batch.get_total_buffer_size(), sink.tell()


def allocations(column, kind, requests):
    # Profiling must not contaminate the timed process.
    import memray

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "batch.bin"
        with memray.Tracker(path):
            analyze(column, kind, requests)
        with memray.FileReader(path) as reader:
            sizes = [r.size for r in reader.get_allocation_records() if r.size > 0]
    return len(sizes), sum(sizes)


def arrow(profile):
    metrics = ("allocations", "allocated_bytes") if profile else (
        "p50_ns", "p95_ns", "exec_s", "utf16_s", "buffer_bytes", "ipc_bytes")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["shape", "utf16", "slots", "operation", "rows", "captures", *metrics])
    for shape, slots, text in corpus():
        kind = {"measure": "Measure", "expression": "Expression"}.get(shape, "Query")
        rows = 2 if units(text) > 16384 else 128
        for captures in ([1, rows] if shape.startswith("filter") else [1]):
            sources = [text.replace("000", f"{i % captures:03}", 1) for i in range(rows)]
            assert len(set(sources)) == captures and all(units(s) == units(text) for s in sources)
            column = pa.array(sources)
            reference = dax.analyze_arrow(column, ALL, kind)
            paths = list(REQUESTS.items())
            sizes = {}
            for op, requests in paths:
                reports = analyze(column, kind, requests)
                check(reports, reference, shape, slots)
                if op == "both":
                    assert reports[0].type.names == ["status", "diagnostics", "l1", "l2",
                                                     "fingerprint_error"]
                sizes[op] = [sum(v) for v in zip(*(storage(r) for r in reports))]
                del reports
            del reference
            samples = defaultdict(list)
            if not profile:
                for _ in range(21):
                    for op, requests in paths:
                        start = perf_counter_ns()
                        analyze(column, kind, requests)
                        samples[op].append(perf_counter_ns() - start)
                    paths.reverse()
            for op, requests in paths:
                if profile:
                    result = allocations(column, kind, requests)
                else:
                    t = sorted(samples[op])
                    rate = 1e9 * rows / t[10]
                    result = (round(t[10] / rows, 1), round(t[19] / rows, 1),
                              round(rate), round(rate * units(text)), *sizes[op])
                writer.writerow([shape, units(text), slots, op, rows, captures, *result])


def summarize(path):
    # Average time (not rates) across executions. Never average percentiles.
    bins = defaultdict(dict)
    with open(path, newline="") as file:
        for row in csv.DictReader(file):
            if row["shape"].startswith("filter"):
                group = row["operation"], row.get("captures", "native")
                bins[group][int(row["utf16"]), row["shape"]] = float(row["p50_ns"])
    print("operation,captures,mix,ns_per_exec,exec_s,utf16_s")
    for (op, captures), times in bins.items():
        for mix, weights in MIXES.items():
            costs = [statistics.mean(times[edge * 3 // 4, f"filter_{p}_{n}"]
                                     for p in (48, 96) for n in (1, 6)) for edge in EDGES]
            ns = statistics.fmean(costs, weights)
            size = statistics.fmean(EDGES, weights) * 3 / 4
            print(f"{op},{captures},{mix},{ns:.1f},{1e9/ns:.0f},{1e9*size/ns:.0f}")


def spark_batches(batches):
    for batch in batches:
        source = batch.column(0)
        start = perf_counter_ns()
        result = dax.analyze_arrow(source, ["l2"], "Query")
        elapsed = perf_counter_ns() - start
        yield pa.record_batch(
            [result.field("l2").cast(pa.binary()), pa.array([elapsed] + [0] * (len(source) - 1))],
            names=["l2", "analysis_ns"],
        )


def spark():
    from pyspark.sql import SparkSession

    # One partition: worker intervals cannot overlap. Time the return trip too.
    session = (SparkSession.builder.master("local[1]").appName("Synthetic L2")
               .config("spark.ui.enabled", "false")
               .config("spark.sql.execution.arrow.maxRecordsPerBatch", 128).getOrCreate())
    try:
        texts = [query(4, p, n) for p in (48, 96) for n in (1, 6)]
        data = session.createDataFrame([(s,) for s in texts] * 512, "source string").cache()
        assert data.count() == 2048
        output = data.mapInArrow(spark_batches, "l2 binary, analysis_ns long")
        print("wall_ns,analysis_ns,other_ns")
        for i in range(23):
            start = perf_counter_ns()
            rows = output.collect()
            wall = perf_counter_ns() - start
            assert len(rows) == 2048 and all(len(row.l2) == 16 for row in rows)
            assert sum(row.analysis_ns > 0 for row in rows) == 16
            worker = sum(row.analysis_ns for row in rows)
            if i >= 2:
                print(f"{wall},{worker},{wall - worker}")
    finally:
        session.stop()


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["inputs"]:
            inputs()
        case ["paired", before, current]:
            paired(before, current)
        case ["arrow" | "allocations" as mode]:
            arrow(mode == "allocations")
        case ["summary", path]:
            summarize(path)
        case ["spark"]:
            spark()
        case _:
            sys.exit("expected inputs | paired BEFORE CURRENT | arrow | allocations | summary CSV | spark")
