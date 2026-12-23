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
