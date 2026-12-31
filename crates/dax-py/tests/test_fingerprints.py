import json
from pathlib import Path

import pytest

import dax_parse as dax


VECTORS = Path(__file__).resolve().parents[3] / "fixtures" / "fingerprint-v1.jsonl"
FIELDS = ["l1", "l2", "l1_canonical", "l2_canonical", "literals", "template"]


def vectors():
    return [json.loads(line) for line in VECTORS.read_text(encoding="utf8").splitlines()]


def test_shared_vectors():
    groups = {}
    reverse = {}
    for row in vectors():
        if row["source"] is None:
            continue
        doc = dax.Document(row["source"], source_kind=row["kind"])
        if row["status"] == "invalid":
            with pytest.raises(SyntaxError) as error:
                doc.analysis()
            assert error.value.diagnostics == doc.diagnostics
            continue
        a = doc.analysis()
        if row["status"] == "empty":
            assert a is None
            continue
        result = a.fingerprints(FIELDS)
        assert result["source_kind"] == row["kind"] and result["version"] == 1
        assert a.fingerprints() == {k: result[k] for k in ("version", "source_kind", "l1", "l2")}
        for level in ("l1", "l2"):
            stream, digest = result[level + "_canonical"], result[level]
            assert type(stream) is bytes and type(digest) is bytes and len(digest) == 16
            if "golden" in row:
                assert [stream.hex(), digest.hex()] == row["golden"][level], row["id"]
            assert groups.setdefault((level, row[level]), (stream, digest)) == (stream, digest)
            assert reverse.setdefault((level, stream), row[level]) == row[level]
        assert [(i, r["slot"]) for i, r in enumerate(result["literals"]) if r["slot"] is not None] == [
            (i, slot) for slot, i in enumerate(row["slots"])
        ]
        template = result["template"].encode("utf-16-le")
        source = row["source"].encode("utf-16-le")
        assert len(result["placeholders"]) == len(row["slots"])
        # Undo replacements from right to left, in the template's coordinate space.
        for slot, i in reversed(list(enumerate(row["slots"]))):
            literal, marker = result["literals"][i], result["placeholders"][slot]
            start, size = 2 * literal["start"], 2 * literal["length"]
            spelling = literal["spelling"].encode("utf-16-le")
            assert source[start:start + size] == spelling
            pos, width = 2 * marker["start"], 2 * marker["length"]
            assert template[pos:pos + width].decode("utf-16-le").startswith("@p")
            template = template[:pos] + spelling + template[pos + width:]
        assert template == source, row["id"]


def test_detached_inspection_and_revision():
    source = '/*😀 @p1*/ ROW("😀", @P0 + -"a""😀")'
    doc = dax.Document(source)
    a = doc.analysis()
    out = a.fingerprints(["literals", "template"])
    assert "l1" not in out and "l2" not in out
    a.release()
    assert a.fingerprints(["template"])["template"] == out["template"]
    for bad in ([], ["l2", "l2"], ["unknown"], ["masked_text"], "l2"):
        with pytest.raises(ValueError):
            a.fingerprints(bad)
    doc.update("1")
    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        a.fingerprints()
    label, literal = out["literals"]
    assert label["role"] == "OutputName" and label["slot"] is None
    assert literal == dict(slot=0, category="StringLiteralToken", spelling='"a""😀"', value='a"😀',
                           start=28, length=7, role="Value", operator="MinusToken", side="Unary",
                           call_start=11, call_length=3, argument=1)
    assert out["template"] == '/*😀 @p1*/ ROW("😀", @P0 + -@p1)'
    assert out["placeholders"] == [dict(start=28, length=3)]


@pytest.mark.parametrize("fields", ["l2", None])
def test_fingerprints_check_revision_before_selector_validation(fields):
    doc = dax.Document("1")
    analysis = doc.analysis()
    with pytest.raises(ValueError) as error:
        analysis.fingerprints(fields)
    assert error.value.code == "InvalidInput"

    doc.update("2")
    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        analysis.fingerprints(fields)


def test_stale_fingerprints_leave_selector_iterator_untouched():
    doc = dax.Document("1")
    analysis = doc.analysis()
    fields = iter(["l2"])
    doc.update("2")
    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        analysis.fingerprints(fields)
    assert doc.analysis().fingerprints(fields) == doc.analysis().fingerprints(["l2"])


def test_fingerprints_recheck_revision_after_selector_iteration():
    doc = dax.Document("1")
    analysis = doc.analysis()

    def fields():
        yield "l2"
        doc.update("2")

    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        analysis.fingerprints(fields())


def test_arrow_matches_scalar_vectors_and_diagnostics():
    import pyarrow as pa

    rows = vectors()
    for kind in {r["kind"] for r in rows}:
        cases = [r for r in rows if r["kind"] == kind]
        inputs = pa.array([r["source"] for r in cases], type=pa.string())
        reports = dax.analyze_arrow(inputs, FIELDS + ["calls", "occurrences"], kind)
        reports.validate(full=True)
        for case, row in zip(cases, reports.to_pylist()):
            assert row["status"] == case["status"] and row["fingerprint_error"] is None
            if row["status"] != "valid":
                assert all(row[k] is None for k in [*FIELDS, "placeholders", "calls", "occurrences"])
                if row["status"] == "invalid":
                    assert row["diagnostics"] == dax.Document(case["source"], source_kind=kind).diagnostics
                else:
                    assert not row["diagnostics"]
                continue
            doc = dax.Document(case["source"], source_kind=kind)
            a = doc.analysis()
            selected = a.fingerprints(FIELDS)
            assert row["diagnostics"] == doc.diagnostics
            assert row["calls"] == a.metrics()["calls"] and row["occurrences"] == a.occurrences()
            for key in [*FIELDS, "placeholders"]:
                assert row[key] == selected[key], (case["id"], key)


def test_arrow_batch_contract():
    import pyarrow as pa

    # Same projection and partitions as dax-arrow's shared_batch_contract.
    cases = {row["id"]: row for row in vectors()}
    inputs = [cases[key]["source"] for key in ("null", "empty", "trivia")]
    inputs.extend(["/*😀*/ F(", cases["escaped"]["source"], cases["string"]["source"]])
    data = pa.array(["skip", *inputs], type=pa.string_view()).slice(1)
    report = dax.analyze_arrow(pa.chunked_array([data[:3], data[3:3], data[3:]]), ["calls", *FIELDS])
    assert [len(c) for c in report.chunks] == [3, 0, 3]
    text, number = pa.string(), pa.int64()
    span = [("start", number), ("length", number)]
    issues = pa.list_(pa.struct([("code", text), ("severity", text), *span]))
    literals = pa.list_(pa.struct([
        ("slot", number), ("category", text), ("spelling", text), ("value", text), *span,
        ("role", text), ("operator", text), ("side", text), ("call_start", number),
        ("call_length", number), ("argument", number),
    ]))

    def product(name, dtype, level="2"):
        return pa.field(name, dtype, metadata={
            "dax.spec": "DAXFP", "dax.version": "1", "dax.level": level, "dax.source_kind": "Expression",
        })

    expected = pa.struct([
        pa.field("status", text), pa.field("diagnostics", issues), pa.field("calls", number),
        product("l1", pa.binary(16), "1"), product("l2", pa.binary(16)),
        product("l1_canonical", pa.binary(), "1"), product("l2_canonical", pa.binary()),
        product("literals", literals), product("template", text), product("placeholders", pa.list_(pa.struct(span))),
        pa.field("fingerprint_error", text),
    ])
    assert report.type.equals(expected, check_metadata=True)
    rows = report.to_pylist()
    assert [row["status"] for row in rows] == ["null", "empty", "empty", "invalid", "valid", "valid"]
    assert rows[3]["diagnostics"] == [
        dict(code=code, severity="Error", start=9, length=0) for code in ("DAXP1001", "DAXP1002")
    ]
    for row in rows[:4]:
        assert all(row[k] is None for k in ["calls", *FIELDS, "placeholders", "fingerprint_error"])
    for row, key in zip(rows[4:], ["escaped", "string"]):
        for level in ("l1", "l2"):
            assert [row[level + "_canonical"].hex(), row[level].hex()] == cases[key]["golden"][level]
    assert rows[4]["literals"] == rows[4]["placeholders"] == []
    assert rows[5]["literals"][0]["length"] == 12
    assert rows[5]["template"] == "@p0" and rows[5]["placeholders"] == [dict(start=0, length=3)]


def test_arrow_selection_context_and_partitioning():
    import pyarrow as pa

    source = '/*😀 @p1*/ ROW("😀", @P0 + -"a""😀")'
    values = [None, "/* */", "(", "F()", source]
    reports = dax.analyze_arrow(pa.array(values), FIELDS)
    for level in ("l1", "l2"):
        digest, stream = (reports.type.field(name) for name in (level, level + "_canonical"))
        assert digest.type == pa.binary(16) and stream.type == pa.binary()
        assert digest.metadata == stream.metadata == {
            b"dax.spec": b"DAXFP", b"dax.version": b"1", b"dax.level": level[1].encode(),
            b"dax.source_kind": b"Expression",
        }
    assert reports[3].as_py()["literals"] == reports[3].as_py()["placeholders"] == []
    assert reports[4].as_py()["placeholders"] == [dict(start=28, length=3)]
    assert reports[4].as_py()["literals"][1]["start"] == 28
    batch = pa.record_batch([reports], names=["analysis"])
    sink = pa.BufferOutputStream()
    with pa.ipc.new_stream(sink, batch.schema) as writer:
        writer.write_batch(batch)
    restored = pa.ipc.open_stream(sink.getvalue()).read_next_batch()
    assert restored.equals(batch, check_metadata=True)
    for ty in (pa.string(), pa.large_string(), pa.string_view()):
        data = pa.array(["skip", *values], type=ty).slice(1)
        split = dax.analyze_arrow(pa.chunked_array([data[:2], data[2:2], data[2:]]), FIELDS)
        assert [len(c) for c in split.chunks] == [2, 0, 3]
        assert split.combine_chunks().equals(reports)
        assert split.type.equals(reports.type, check_metadata=True)
    for field in FIELDS:
        single = dax.analyze_arrow(pa.array(values), [field])
        assert single.type.names == ["status", "diagnostics", field] + (
            ["placeholders"] if field == "template" else []) + ["fingerprint_error"]
        assert single.field(field).equals(reports.field(field))
    parallel = dax.analyze_arrow(pa.array(values * 900), FIELDS)
    parallel.validate(full=True)
    assert parallel.equals(pa.concat_arrays([reports] * 900))
    empty = dax.analyze_arrow(pa.chunked_array([], pa.string()), ["l1"], "measure")
    assert empty.num_chunks == 0 and empty.type.field("l1").metadata[b"dax.source_kind"] == b"Measure"


def test_masked_query_display_preserves_original_facts_and_partitions():
    import pyarrow as pa

    values = [
        'EVALUATE ROW("Display label", "sample", "Count", 42) // private note',
        None, "", "/*private*/", 'EVALUATE ROW("secret",',
        "EVALUATE/*gap*/'Sales 😀'[Amount]--private\r\n",
        '''EVALUATE ROW("a""/*secret*/", '😀'[Value] + @p0 - -4, "a""/*secret*/", DT"2025-01-01")''',
    ]
    expected = [
        "EVALUATE ROW(<string>, <string>, <string>, <number>) ",
        None, None, None, None,
        "EVALUATE 'Sales 😀'[Amount]\r\n",
        "EVALUATE ROW(<string>, '😀'[Value] + @p0 - -<number>, <string>, <datetime>)",
    ]
    data = pa.array(values, type=pa.large_string())
    chunks = pa.chunked_array([data[:2], data[2:2], data[2:]])
    fields = ["l2", "occurrences"]
    original = dax.analyze_arrow(data, fields, "Query")
    report = dax.analyze_arrow(chunks, [*fields, "masked_text"], "Query")
    report.validate(full=True)
    assert [len(c) for c in report.chunks] == [2, 0, 5]
    assert report.type.names == ["status", "diagnostics", *fields, "masked_text", "fingerprint_error"]
    assert report.type.field("masked_text").equals(pa.field("masked_text", pa.string()), check_metadata=True)
    combined = report.combine_chunks()
    assert combined.field("status").to_pylist() == ["valid", "null", "empty", "empty", "invalid", "valid", "valid"]
    assert combined.field("masked_text").to_pylist() == expected
    for name in original.type.names:
        assert combined.field(name).equals(original.field(name))
    only = dax.analyze_arrow(data, ["masked_text"], "Query")
    assert only.type.names == ["status", "diagnostics", "masked_text", "fingerprint_error"]
    assert only.field("masked_text").to_pylist() == expected
    with pytest.raises(ValueError, match="duplicate"):
        dax.analyze_arrow(data, ["masked_text", "masked_text"])


def test_arrow_limit_keeps_diagnostics_and_next_row():
    import pyarrow as pa

    deep = "(" * 300 + "1" + ")" * 300
    rows = dax.analyze_arrow(pa.array([deep, "1"]), ["calls", "l2", "literals"]).to_pylist()
    assert rows[0]["status"] == "invalid" and rows[0]["fingerprint_error"] == "LimitExceeded"
    assert rows[0]["diagnostics"] == dax.Document(deep).diagnostics
    assert rows[0]["l2"] is rows[0]["literals"] is None
    assert rows[1]["fingerprint_error"] is None and rows[1]["calls"] == 0 and len(rows[1]["l2"]) == 16
    masked = dax.analyze_arrow(pa.array(["2", deep, "1"]), ["masked_text"]).to_pylist()
    assert masked[1]["status"] == "invalid" and masked[1]["fingerprint_error"] == "LimitExceeded"
    assert masked[1]["diagnostics"] == rows[0]["diagnostics"]
    assert [row["masked_text"] for row in masked] == ["<number>", None, "<number>"]
