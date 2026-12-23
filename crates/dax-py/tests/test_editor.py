from pathlib import Path

import pytest
from dax_parse import Document, DocumentError
from dax_parse.text import to_utf16, to_index


def cases(name):
    file = Path(__file__).parents[3] / "fixtures" / f"editor-{name}.tsv"
    for line in file.read_text(encoding="utf8").splitlines():
        yield line.replace("\\r\\n", "\r\n").split("\t")


def test_gaps():
    docs = {"Expression": Document(""), "Query": Document("", source_kind="Query")}
    for marked, confidence, expected, *kind in cases("calls"):
        doc = docs[kind[0] if kind else "Expression"]
        source = marked.replace("|", "")
        doc.update(source)
        c = doc.cursor(to_utf16(source, marked.index("|")))
        result = c.calls()
        assert result.confidence == confidence
        rows = []
        for call in result.value:
            s, n = call.callee
            name = source[to_index(source, s):to_index(source, s+n)]
            rows.append(f"{name}:{call.position}:{call.slot or '-'}")
        assert (",".join(rows) or "-") == expected
        for i in range(len(source)+1):
            doc.cursor(to_utf16(source, i)).neighbors()
        doc.update(source)
        with pytest.raises(DocumentError, match="StaleRevision"):
            c.calls()
    with pytest.raises(ValueError):
        Document("😀").cursor(1)


def test_grammar():
    for kind, marked, end, required, excluded, *options in cases("grammar"):
        doc = Document(marked.replace("|", ""), source_kind=kind,
                       max_depth=int(options[0]) if options else 256,
                       allow_leading_equals=options[1:2] == ["true"])
        result = doc.cursor(to_utf16(doc.source, marked.index("|"))).expectations()
        if len(options) > 2:
            assert result.confidence == options[2]
        fact = result.value
        choices = {item.spelling or item.role for item in fact.items}
        assert fact.can_terminate == (end == "1")
        assert set(required.split()) - {"-"} <= choices and excluded not in choices


def test_scope():
    for kind, marked, names, resolution, count, status in cases("scope"):
        d = Document(marked.replace("|", ""), source_kind=kind)
        c = d.cursor(to_utf16(d.source, marked.index("|")))
        assert ",".join(d.source[s:s+n] for s, n in c.visible().value) == names.strip("-")
        assert c.definition().value.kind == resolution
        assert (len(c.references().value), c.references().confidence) == (int(count), status)


def test_explain():
    for source, i, hint, group in cases("explain"):
        d = Document(source)
        original = d.diagnostics
        assert hint in d.explain(int(i)).hint
        assert not d.explain(int(i)).grouped
        assert ",".join(map(str, d.explain(int(i), group=True).grouped)) == group.strip("-")
        assert original == d.diagnostics


def test_corrections():
    from dax_parse.editor import Refusal
    for kind, source, i, expected in cases("corrections"):
        d = Document(source, source_kind=kind)
        p = d.correction(int(i))
        assert d.source == source
        if expected == "-":
            assert isinstance(p, Refusal) and p.reason
        else:
            assert len(p.changes) == 1
            with pytest.raises(DocumentError, match="ForeignDocument"):
                p.apply(d.snapshot())
            p.apply(d)
            assert d.source == expected
            with pytest.raises(DocumentError, match="StaleRevision"):
                p.apply(d)


def test_rename():
    for kind, marked, name, expected in cases("rename"):
        d = Document(marked.replace("|", ""), source_kind=kind)
        c = d.cursor(to_utf16(d.source, marked.index("|")))
        result = c.rename(name)
        if expected.startswith("!"):
            assert result.reason == expected[1:]
        else:
            result.apply(d)
            assert d.source == expected
            with pytest.raises(DocumentError, match="StaleRevision"):
                result.apply(d)
