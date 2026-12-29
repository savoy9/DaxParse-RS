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


def ipc(table, fmt):
    buf = pa.BufferOutputStream()
    writer = pa.ipc.new_stream if fmt == "arrow" else pa.ipc.new_file
    with writer(buf, table.schema) as out:
        out.write_table(table, max_chunksize=2)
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
        "calls", "variables", "outputs", "declarations", "occurrences", "edges",
        "cycles", "reachable", "max_chain", "l1", "l2", "l1_canonical",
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
            compare(analysis, dax.analyze_arrow(values, fields))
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


if __name__ == "__main__":
    parity()
    mixed()
    print("Python and CLI products, metadata and mixed-kind values agree")
