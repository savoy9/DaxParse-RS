from pathlib import Path

import pytest
from dax_parse import Document, DocumentError
from dax_parse.text import to_utf16, to_index


def cases(name):
    file = Path(__file__).parents[3] / "fixtures" / f"editor-{name}.tsv"
    for line in file.read_text(encoding="utf8").splitlines():
        yield line.replace("\\r\\n", "\r\n").split("\t")


def test_gaps():
    doc = Document("")
    for marked, confidence, expected in cases("calls"):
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
