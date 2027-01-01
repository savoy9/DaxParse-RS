import pytest
import dax_parse as dax
from dax_parse.syntax import Call
from pathlib import Path


fixtures = Path(__file__).resolve().parents[3] / "fixtures"


def test_shared_metrics():
    keys = "calls max_call_depth max_expression_depth argument_slots supplied omitted references variables max_scope_depth"
    for line in (fixtures / "metrics.tsv").read_text(encoding="utf8").splitlines():
        kind, source, expected = line.split("\t")
        a = dax.Document(source, source_kind=kind).analysis()
        assert a.metrics() == dict(zip(keys.split(), map(int, expected.split())))


def test_shared_ownership():
    for line in (fixtures / "analysis.tsv").read_text(encoding="utf8").splitlines():
        kind, source, expected = line.split("\t")
        a = dax.Document(source, source_kind=kind).analysis()
        ids = [r["id"] for r in a.outputs() + a.declarations()]
        edges = []
        for u in a.occurrences():
            target = ids.index(u["target"]) if u["target"] else "?" if u["ambiguous"] else "-"
            edges.append(f'{ids.index(u["owner"])}:{target}')
        assert " ".join(edges) == expected, source
        if "😀" in source:
            assert a.occurrences()[0]["start"] == 7
            assert a.occurrences()[0]["name"] == "a]b"


def test_catalog_is_per_call_and_preserves_occurrences_and_fingerprints():
    a = dax.Document("EVALUATE { T[M], T[M] }", source_kind="Query").analysis()
    fields = ["l1", "l2", "l1_canonical", "l2_canonical"]
    keys = a.fingerprints(fields)
    plain = a.occurrences()
    assert [o["start"] for o in plain] == [11, 17]
    assert all(o["kind"] == "Column" and "catalog_status" not in o for o in plain)
    for catalog, index in [([("T", "M", "Measure")], 0),
                           ([("U", "M", "Measure"), ("t", "m", "Column")], 1)]:
        assert a.occurrences(catalog=catalog) == [
            dict(o, catalog_status="qualified_candidate", catalog_index=index) for o in plain
        ]
    assert a.occurrences(catalog=[]) == [
        dict(o, catalog_status="no_candidate", catalog_index=None) for o in plain
    ]
    assert a.occurrences() == plain
    assert a.fingerprints(fields) == keys


def test_catalog_bare_names_need_home_and_do_not_choose_between_kinds():
    a = dax.Document("[M] + T[M] + [X]", source_kind="CalculatedColumn").analysis()
    column = ("T", "M", "Column")
    measure = ("U", "M", "Measure")
    for catalog, home, status, index in [
        ([column], None, "no_candidate", None),
        ([column], "t", "bare_candidate", 0),
        ([measure], "T", "bare_candidate", 0),
        ([column, measure], "T", "conflict", None),
        ([measure, column], None, "conflict", None),
        ([column, ("t", "m", "Column")], "T", "conflict", None),
    ]:
        bare, qualified, missing = a.occurrences(catalog=catalog, home_table=home)
        assert bare["kind"] == "Measure"
        assert (bare["catalog_status"], bare["catalog_index"]) == (status, index)
        assert (missing["catalog_status"], missing["catalog_index"]) == ("no_candidate", None)
    assert (qualified["catalog_status"], qualified["catalog_index"]) == ("conflict", None)


def test_catalog_guards_are_not_binding_or_validation():
    catalog = [("T", "M", "Measure")]
    for source, expected in [
        ("DEFINE TABLE t={1} EVALUATE {T[M]}", ["blocked"]),
        ("DEFINE VAR T=1 EVALUATE {T,T[M]}", [None, "qualified_candidate"]),
        ("DEFINE MEASURE T[M]=7 EVALUATE {T[M],[M]}", ["blocked", "blocked"]),
        ("DEFINE MEASURE U[M]=7 EVALUATE {T[M]}", ["blocked"]),
        ("EVALUATE {T[M]} EVALUATE {1} WITH VISUAL SHAPE AXIS 0 GROUP [M] TOTAL [Flag]",
         ["qualified_candidate", "blocked", "blocked"]),
        ('EVALUATE {SUMX(ROW("T[M]",1),T[M])}', [None, None, "qualified_candidate"]),
        ('EVALUATE {SUMX(ROW("M",1),[M])}', [None, None, "bare_candidate"]),
    ]:
        a = dax.Document(source, source_kind="Query").analysis()
        plain = a.occurrences()
        uses = a.occurrences(catalog=catalog)
        assert [o["catalog_status"] for o in uses] == expected, source
        for use, status in zip(uses, expected):
            assert use.pop("catalog_status") == status
            assert use.pop("catalog_index") == (None if status in (None, "blocked") else 0)
        assert uses == plain
    visual = dax.Document("[M]", source_kind="VisualCalculation").analysis()
    assert visual.occurrences(catalog=catalog)[0]["catalog_status"] == "blocked"


def test_catalog_validation_and_revision():
    doc = dax.Document("1")
    a = doc.analysis()
    for options in [
        dict(home_table="T"), dict(catalog=[], home_table=""),
        dict(catalog=b""),
        dict(catalog=[("T", "", "Column")]), dict(catalog=[("T", "X", "Table")]),
    ]:
        with pytest.raises(ValueError):
            a.occurrences(**options)
    doc.update("T[X]")
    for options in [dict(catalog=[("T", "X", "Column")]), dict(home_table="T")]:
        with pytest.raises(dax.DocumentError, match="StaleRevision"):
            a.occurrences(**options)


def test_visibility():
    doc = dax.Document("VAR x=1 RETURN TOPN(3, VAR x=x RETURN F(x), x)")
    a = doc.analysis()
    outer, inner = a.declarations()
    top, f = doc.root.walk(Call)
    assert inner["shadowed"] == outer["id"]
    assert a.visible(top) == [outer["id"]] and a.visible(f) == [inner["id"]]
    assert a.traverse(f, "parents")["edges"][0]["target"] == inner["id"]
    assert a.traverse(f)["max_chain"] == 1
    with pytest.raises(dax.DocumentError, match="ForeignDocument"):
        a.visible(doc.snapshot().root)
    doc.update("1")
    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        doc.analysis().visible(top)


def test_shared_graph():
    for line in (fixtures / "graph.tsv").read_text(encoding="utf8").splitlines():
        kind, source, chain, reached, cyclic, edges = line.split("\t")
        a = dax.Document(source, source_kind=kind).analysis()
        g = a.graph()
        assert g["max_chain"] == (None if chain == "-" else int(chain))
        assert [len(g[k]) for k in ("reachable", "cycles", "edges")] == list(map(int, (reached, cyclic, edges)))
        if "a+a+a" in source:
            assert g["edges"][0]["sites"] == [0, 1, 2]


def test_arrow_matches_detached_scalar_facts():
    import pyarrow as pa
    fields = "outputs declarations occurrences edges cycles reachable max_chain calls max_scope_depth references".split()
    for kind in ("Expression", "Query", "UdfBody"):
        inputs = [None, "", "  ", "// comment", "/*", '/*😀*/ F(', 'EVALUATE {1} EVALUATE {']
        for file in ("analysis", "graph", "metrics"):
            for line in (fixtures / f"{file}.tsv").read_text(encoding="utf8").splitlines():
                entry, source, *_ = line.split("\t")
                if entry == kind:
                    inputs.append(source)
        expected = []
        for source in inputs:
            row = dict.fromkeys(fields)
            row.update(status="null", diagnostics=[])
            if source is not None:
                doc = dax.Document(source, source_kind=kind)
                try:
                    a = doc.analysis()
                except SyntaxError as e:
                    row.update(status="invalid", diagnostics=e.diagnostics)
                else:
                    if a is None:
                        row.update(status="empty")
                    else:
                        row.update(status="valid", diagnostics=doc.diagnostics, outputs=a.outputs(),
                                   declarations=a.declarations(), occurrences=a.occurrences(), **a.graph())
                        row.update({k: v for k, v in a.metrics().items() if k in fields})
            expected.append(row)
        for dtype in [pa.string(), pa.large_string(), pa.string_view()]:
            values = pa.array(["skip", *inputs], type=dtype).slice(1)
            for data in [values, pa.chunked_array([values[:4], values[4:]])]:
                report = dax.analyze_arrow(data, fields, kind)
                report.validate(full=True)
                assert report.to_pylist() == expected


def test_catalog_arrow_matches_scalar_across_chunks_and_workers():
    import pyarrow as pa

    sources = [None, "// empty", "T[M] +", "1", "T[M] + [M]", "/*😀*/ 'É😀''x'[a]]β]", "SUM(T[X])"]
    values = pa.array(sources * 600, type=pa.string_view())
    chunks = pa.chunked_array([values[:2], values[2:2], values[2:]])
    fields = ["occurrences", "l1", "l2", "l1_canonical", "l2_canonical"]
    options = dict(catalog=[("T", "M", "Column"), ("é😀'x", "A]Β", "Measure")], home_table="T")
    kind = "CalculatedColumn"
    plain = dax.analyze_arrow(chunks, fields, kind)
    report = dax.analyze_arrow(chunks, fields, kind, **options)
    report.validate(full=True)
    assert [len(c) for c in report.chunks] == [2, 0, len(values) - 2]
    expected = plain.slice(0, len(sources)).to_pylist()
    for row, source in zip(expected, sources):
        if row["status"] == "valid":
            row["occurrences"] = dax.Document(source, source_kind=kind).analysis().occurrences(**options)
    unicode_use, = expected[5]["occurrences"]
    assert (unicode_use["start"], unicode_use["length"], unicode_use["catalog_index"]) == (7, 14, 1)
    assert report.to_pylist() == expected * 600
    empty = pa.chunked_array([], type=pa.string_view())
    assert dax.analyze_arrow(empty, fields, kind, catalog=[]).type == report.type
    assert dax.analyze_arrow(empty, fields, kind, catalog=None).type == plain.type
    with pytest.raises(ValueError, match="occurrences"):
        dax.analyze_arrow(empty, ["calls"], catalog=[])


def test_analysis_selection_and_parallel_offsets():
    import pyarrow as pa
    values = pa.array([None, "1", "(", "VAR a=1 RETURN a+a+a"] * 1100)
    metrics = dax.analyze_arrow(values, ["calls", "variables"])
    assert metrics.type.names == ["status", "diagnostics", "calls", "variables"]
    assert metrics.field("variables").to_pylist() == [None, 0, None, 1] * 1100
    report = dax.analyze_arrow(values, ["edges", "occurrences", "reachable"])
    report.validate(full=True)
    assert report[1].as_py()["edges"] == []
    assert report[2].as_py()["edges"] is None
    assert report[-1].as_py()["edges"][0]["sites"] == [0, 1, 2]
    assert report.to_pylist() == report[:4].to_pylist() * 1100
    for fields in ([], ["bad"], ["calls", "calls"]):
        with pytest.raises(ValueError):
            dax.analyze_arrow(values, fields)


def test_analysis_captures_status_revision_and_diagnostics_together():
    doc = dax.Document("1")
    handle = doc._handle

    class Interleaved:
        def analysis_status(self):
            result = handle.analysis_status()
            handle.update("F(" if handle.is_valid else "1")
            return result

        def __getattr__(self, key):
            return getattr(handle, key)

    doc._handle = Interleaved()
    analysis = doc.analysis()
    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        analysis.metrics()
    diagnostics = doc.diagnostics
    with pytest.raises(SyntaxError) as error:
        doc.analysis()
    assert error.value.diagnostics == diagnostics and doc.is_valid


def test_analysis_lifetime():
    doc = dax.Document('EVALUATE {"😀"} EVALUATE {2}', source_kind="Query")
    analysis = doc.analysis()
    outputs = analysis.outputs()
    analysis.release()
    assert analysis.outputs() == outputs and outputs[1]["start"] == 16
    doc.update('EVALUATE {1} EVALUATE {')
    with pytest.raises(dax.DocumentError, match="StaleRevision"):
        analysis.outputs()
    with pytest.raises(SyntaxError) as error:
        doc.analysis()
    assert error.value.diagnostics == doc.diagnostics
    doc.update("// empty")
    assert doc.analysis() is None
    assert len(outputs) == 2
