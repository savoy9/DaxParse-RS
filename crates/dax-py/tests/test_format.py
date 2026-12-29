import json
import sys
from pathlib import Path

import pytest

import dax_parse as dax


def test_shared_format_goldens():
    path = Path(__file__).resolve().parents[3] / "fixtures" / "format.jsonl"
    with path.open(encoding="utf8") as rows:
        for line in rows:
            row = json.loads(line)
            case, source, expected = row.pop("id"), row.pop("source"), row.pop("expected")
            parse = {key: row.pop(key) for key in ("source_kind", "allow_leading_equals", "max_depth")
                     if key in row}
            doc = dax.Document(source, **parse)
            if expected is None:
                for call in (lambda: doc.format(**row), lambda: dax.format(source, **parse, **row)):
                    with pytest.raises(SyntaxError) as exc:
                        call()
                    assert exc.value.code == "SyntaxRejected"
                    assert exc.value.diagnostics == doc.diagnostics
            else:
                assert doc.format(**row) == expected, case
                assert dax.format(source, **parse, **row) == expected, case


def test_format_keeps_views_and_original_utf16_diagnostics():
    doc = dax.Document("sum(T[X])")
    root, analysis = doc.root, doc.analysis()
    assert doc.format(known_functions=["SUM"]) == "SUM ( T[X] )"
    assert doc.revision == 0 and root.text == doc.source == "sum(T[X])"
    assert analysis.metrics()["calls"] == 1

    broken = "/*😀*/ f(1 +"
    doc.update(broken)
    root, original = doc.root, doc.diagnostics
    assert original == dax.validate(broken)["diagnostics"]
    for call in (doc.format, lambda: dax.format(broken)):
        with pytest.raises(SyntaxError) as exc:
            call()
        assert exc.value.code == "SyntaxRejected" and exc.value.diagnostics == original
    assert doc.revision == 1 and doc.source == broken and root.text == "f(1 +"
    doc.apply_edits([(12, 0, "2)")])
    assert doc.format() == "/*😀*/ f ( 1 + 2 )"


def test_format_snapshots_diagnostics_before_exception_delivery():
    doc = dax.Document("/*😀*/ (x:futureHint)=>MyFunc(x+", source_kind="UdfBody")
    original = doc.diagnostics

    def update_on_refusal(frame, event, arg):
        if (frame.f_code is dax.Document.format.__code__ and event == "exception"
                and isinstance(arg[1], SyntaxError)):
            doc.update("(x)=>x")
        return update_on_refusal

    previous = sys.gettrace()
    try:
        sys.settrace(update_on_refusal)
        with pytest.raises(SyntaxError) as exc:
            doc.format()
    finally:
        sys.settrace(previous)
    assert doc.revision == 1 and doc.is_valid
    assert exc.value.code == "SyntaxRejected" and exc.value.diagnostics == original


def test_format_rejects_revision_change_while_reading_names():
    doc = dax.Document("sum(1)")

    def names():
        doc.update("sum(2)")
        yield "SUM"

    with pytest.raises(dax.DocumentError) as exc:
        doc.format(known_functions=names())
    assert exc.value.code == "StaleRevision"
    assert doc.source == "sum(2)"


def test_format_rejects_invalid_options_and_spelling():
    for opts in (dict(line_width=True), dict(line_width=-1), dict(line_width=2**32),
                 dict(compact_parentheses=1), dict(leading_commas=None)):
        with pytest.raises(ValueError) as exc:
            dax.format("1", **opts)
        assert exc.value.code == "InvalidOptions"
    for names in ("SUM", [1], ["\ud800"]):
        with pytest.raises(ValueError) as exc:
            dax.format("1", known_functions=names)
        assert exc.value.code == "InvalidInput"
