"""Compare the built CLI and the local Python extension through PyArrow IPC."""
import json
import subprocess
import sys

import dax_parse as dax
import pyarrow as pa


def cli(data, *args, status=0):
    run = subprocess.run([sys.argv[1], *args], input=data, capture_output=True)
    assert run.returncode == status, (args, run.returncode, run.stderr)
    return run.stdout


def ipc(table, fmt, chunk_size=2):
    buf = pa.BufferOutputStream()
    writer = pa.ipc.new_stream if fmt == "arrow" else pa.ipc.new_file
    with writer(buf, table.schema) as out:
        out.write_table(table, max_chunksize=chunk_size)
    return buf.getvalue().to_pybytes()


def read(data, fmt):
    reader = pa.ipc.open_stream if fmt == "arrow" else pa.ipc.open_file
    result = reader(data).read_all()
    result.validate(full=True)
    return result


def compare(table, report):
    for field in report.type:
        actual = table.schema.field(field.name)
        assert actual.equals(field, check_metadata=True), (actual, field, actual.metadata, field.metadata)
        assert table[field.name].combine_chunks().equals(report.field(field.name)), field.name


def parity():
    fields = [
        "variables", "calls", "outputs", "declarations", "occurrences", "edges",
        "cycles", "reachable", "max_chain", "l2", "l1", "l1_canonical",
        "l2_canonical", "literals", "template",
    ]
    for ty in (pa.string(), pa.large_string(), pa.string_view()):
        values = pa.array([None, "", " // note", "/*😀*/[x] +", "1",
                           'VAR x = 42 RETURN ROW("😃", x + [A])'], type=ty)
        table = pa.table({"dax": values, "id": range(len(values))})
        for source, target in [("arrow", "arrow-file"), ("arrow-file", "arrow")]:
            data = ipc(table, source)
            opts = ["--input-format", source, "--format", target, "--keep", "id"]
            check = read(cli(data, "check", *opts, status=1), target)
            compare(check, dax.validate_arrow(values))
            analysis = read(cli(data, "analyze", *opts, "--select",
                                "diagnostics,refs," + ",".join(fields)), target)
            report = dax.analyze_arrow(values, fields)
            compare(analysis, report)
            assert analysis.column_names[3:-1] == [f.name for f in report.type]
            assert analysis["refs"].combine_chunks().equals(dax.extract_references_arrow(values))
            assert analysis["id"].equals(table["id"])
            assert analysis["row_index"].to_pylist() == list(range(len(values)))
            assert analysis["l1"].type == pa.binary(16)
            assert analysis["refs"][3].as_py()[0]["start"] == 6
            for cmd, keys in [("fingerprint", ["l1", "l2"]), ("literals", ["literals"]),
                              ("template", ["template"])]:
                compare(read(cli(data, cmd, *opts), target), dax.analyze_arrow(values, keys))


def mixed():
    kinds = ["Query", "Expression", "UdfBody", "Measure"] * 300
    text = ["EVALUATE {1}", "EVALUATE {1}", "(x: Mystery) => x", None] * 300
    table = pa.table({"dax": text, "kind": kinds})
    args = ["fingerprint", "--input-format", "arrow", "--kind-column", "kind",
            "--format", "arrow", "--batch-size", "512"]
    data = ipc(table, "arrow")
    result = read(cli(data, *args), "arrow")
    assert result["source_kind"].to_pylist() == kinds
    assert b"dax.source_kind" not in result.schema.field("l2").metadata
    for i in range(4):
        expected = dax.analyze_arrow(pa.array([text[i]], type=pa.string()), ["l2"], kinds[i])
        for key in ["l2", "status", "diagnostics"]:
            assert result[key].to_pylist()[i::4] == [expected.field(key)[0].as_py()] * 300
    cli(data, *args, "--deny-warnings", status=1)
    cli(data, *args, "--fail-on-invalid", status=1)
    for bad in [pa.table({"dax": [1]}), pa.table({"wrong": ["1"]}),
                pa.table({"dax": [None]}), pa.table({"dax": ["1"], "kind": [1]}),
                pa.table({"dax": ["1"], "kind": ["not-a-kind"]})]:
        cli(ipc(bad, "arrow"), *args, status=3)
    rows = [json.loads(line) for line in cli(data, "check", "--input-format", "arrow",
                                             "--kind-column", "kind", status=1).splitlines()]
    assert [r["status"] for r in rows] == result["status"].to_pylist()


def kept_views():
    n = 2048
    text = ["1 /*" + str(i) + "a" * 128 + "*/" for i in range(n)]
    table = pa.table({
        "dax": pa.array(text, type=pa.string_view()),
        "lists": pa.ListViewArray.from_arrays(
            [i ^ 1 for i in range(n)], [1] * n, pa.array(text, type=pa.string_view())),
        "nested": pa.array([{"items": [v.encode()]} for v in text],
                           type=pa.struct([("items", pa.list_(pa.binary_view()))])),
    })
    data = ipc(table, "arrow", n)
    for fmt in ["arrow", "arrow-file"]:
        out = cli(data, "check", "--input-format", "arrow", "--format", fmt, "--keep-all")
        assert len(out) < 2 * len(data), (fmt, len(out), len(data))
        assert read(out, fmt).select(table.column_names).equals(table)
    duplicate = pa.StructArray.from_arrays([pa.array([1]), pa.array([2])], names=["x", "x"])
    data = ipc(pa.table({"dax": ["1"], "meta": duplicate}), "arrow")
    for fmt in ["jsonl", "arrow"]:
        cli(data, "--input-format", "arrow", "--format", fmt, "--keep", "meta", status=3)


def encoded_views():
    n = 4096
    data = pa.array(["x" * 128 + str(i) for i in range(n)], type=pa.string_view())
    ids = pa.array([3 if i % 5 else 7 for i in range(n)], type=pa.int8())
    binary = pa.array([None if i % 3 else b"y" * 160 for i in range(n)], type=pa.binary_view())
    offsets = pa.array([i for i in range(n)], type=pa.int32())
    cases = {
        "sparse": pa.UnionArray.from_sparse(ids, [data, binary], type_codes=[3, 7]),
        "dense": pa.UnionArray.from_dense(ids, offsets, [data, binary], type_codes=[3, 7]),
    }
    for width in [pa.int16(), pa.int32(), pa.int64()]:
        ends = pa.array([*range(3, n, 3), n], type=width)
        cases[f"run-{width}"] = pa.RunEndEncodedArray.from_arrays(ends, data[:len(ends)])
    sizes = []
    for name, column in cases.items():
        table = pa.table({"dax": ["1"] * n, "meta": column})
        payload = ipc(table, "arrow", n)
        for fmt in ["arrow", "arrow-file"]:
            out = cli(payload, "analyze", "--select", "calls", "--input-format", "arrow",
                      "--format", fmt, "--keep-all")
            actual = read(out, fmt)
            assert actual.schema.field("meta").equals(table.schema.field("meta"), check_metadata=True)
            assert actual["meta"].to_pylist() == column.to_pylist()
            assert actual["row_index"].to_pylist() == list(range(n))
            sizes.append((name, fmt, len(payload), len(out)))
    print("4096 rows: case, transport, input bytes, output bytes", sizes)
    assert all(out < 2 * size for _, _, size, out in sizes), sizes


def union_dictionaries():
    # The second output slice selects no keys, but its dictionary must not change.
    n = 256
    values = pa.array(["a", "b"] * n).dictionary_encode()
    ids = pa.array([3] * n + [7] * n, pa.int8())
    offsets = pa.array([*range(n)] * 2, pa.int32())
    grouped = pa.UnionArray.from_dense(ids, offsets, [values[:n], pa.array(range(n))],
                                       type_codes=[3, 7])
    views = pa.ListViewArray.from_arrays(offsets, [1] * n + [0] * n, values)
    nested = pa.UnionArray.from_dense(
        pa.array([0] * (2 * n), pa.int8()), pa.array(range(2 * n), pa.int32()),
        [pa.StructArray.from_arrays([grouped, views], names=["grouped", "views"])])
    table = pa.table({"dax": ["1"] * (2 * n), "grouped": grouped, "nested": nested})
    data = ipc(table, "arrow-file", len(table))
    for fmt in ["arrow-file", "arrow"]:
        result = read(cli(data, "--input-format", "arrow-file", "--format", fmt,
                          "--keep-all"), fmt)
        for key in ["grouped", "nested"]:
            assert result.schema.field(key).equals(table.schema.field(key), check_metadata=True)
            assert result[key].to_pylist() == table[key].to_pylist()
        for chunk in result["grouped"].chunks:
            assert chunk.field(0).dictionary.equals(values.dictionary)


if __name__ == "__main__":
    parity()
    mixed()
    kept_views()
    encoded_views()
    union_dictionaries()
    print("Python and CLI products, metadata and mixed-kind values agree")
