from pathlib import Path

import pytest
import dax_parse as dax
from dax_parse.syntax import Call, ReferenceUse, Variation, Membership, Binary

fixtures = Path(__file__).resolve().parents[3] / "fixtures"


def test_document_lifetime():
    for row in (fixtures / "documents.tsv").read_text(encoding="utf8").splitlines():
        kind, source, expected = row.split("\t")
        doc = dax.Document(source, source_kind=kind)
        assert [r.span for r in doc.root.walk(ReferenceUse)] == [
            (r["start"], r["length"]) for r in doc.references()]
        assert "".join("".join(v.text for v in t.leading_trivia) + t.text +
                       "".join(v.text for v in t.trailing_trivia) for t in doc.root.tokens()) == source
        doc.update(source)
        fork = doc.snapshot()
        assert doc.revision == 1 and fork.revision == 0
        assert fork.options == doc.options and fork.options.source_kind == kind
        assert fork.is_valid == (expected == "true")
        issues = doc.diagnostics
        doc.update("(")
        assert fork.source == source and fork.diagnostics == issues
        if fork.is_valid:
            strict = dax.Document(source, source_kind=kind, strict=True)
            assert strict.diagnostics == issues
            strict.update("(")
            assert not strict.is_valid
        else:
            with pytest.raises(SyntaxError) as exc:
                dax.Document(source, source_kind=kind, strict=True)
            assert exc.value.code == "SyntaxRejected" and exc.value.diagnostics == issues
        assert len(dax.format_diagnostics(source, issues)) == len(issues)


def test_document_errors():
    doc = dax.Document("=1", allow_leading_equals=True)
    assert doc.is_valid and not dax.Document("F(1)", max_depth=0).is_valid
    with pytest.raises(ValueError) as exc:
        doc.update("\udfff")
    assert exc.value.code == "InvalidInput" and doc.revision == 0
    for opts in [dict(source_kind="bad"), dict(max_depth=257), dict(strict=1)]:
        with pytest.raises(ValueError) as exc:
            dax.Document("", **opts)
        assert exc.value.code == "InvalidOptions"


def test_live_syntax():
    from dax_parse.syntax import Name
    from dax_parse.text import to_index, to_utf16
    doc = dax.Document("/*😀*/[A]]b]\r\n")
    assert to_index(doc.source, 6) == 5 and to_utf16(doc.source, 5) == 6
    with pytest.raises(ValueError):
        to_index(doc.source, 3)
    with pytest.raises(ValueError):
        doc.token_at(3)
    node = next(doc.root.walk(Name, name="a]B"))
    assert node.text == "[A]]b]" and node == doc.token_at(6).parent
    assert node != doc.snapshot().token_at(6).parent
    it = node.ancestors()
    assert next(it) == doc.root
    doc.update("1 garbage")
    with pytest.raises(dax.DocumentError):
        next(it)
    with pytest.raises(dax.DocumentError):
        _ = node.span
    eof = doc.token_at(9)
    skipped = doc.token_at(2).parent
    assert skipped.owner_token == eof and next(eof.leading_trivia).structure == skipped
    assert dax.Document("1").root.text == "1"


def test_typed_operands():
    for source, states in [("F()", []), ("F(1,,3)", ["Present", "Omitted", "Present"]),
                           ("F(1,", ["Present", "Missing"]), ("F(1+,2)", ["Recovered", "Present"])]:
        slots = next(dax.Document(source).root.walk(Call, name="f")).arguments
        assert [a.state for a in slots] == states
        with pytest.raises(IndexError):
            _ = slots[len(slots)]
    doc = dax.Document("DIVIDE([Net], T[X].[Date])")
    call = next(doc.root.walk(Call))
    first, = call.arguments[0].expression.walk(ReferenceUse)
    assert first.text == "[Net]"
    col, = doc.root.walk(ReferenceUse, name="x")
    assert col.qualifier.text == "T" and col.member.text == "[X]"
    assert not list(next(doc.root.walk(Variation)).suffix.walk(ReferenceUse))
    expr = next(dax.Document("-1 + 2 * 3 IN {5}").root.walk(Membership))
    assert expr.operator.text == "IN" and isinstance(expr.left, Binary)
    assert expr.left.right.operator.text == "*"


def test_contextual_binding():
    from dax_parse.syntax import Variable, Function
    doc = dax.Document("VAR x = 1 RETURN F(x)")
    x, = doc.root.walk(Variable, name="X")
    use, = next(doc.root.walk(Call)).walk(ReferenceUse, name="x")
    assert use.declaration == x
    doc = dax.Document("DEFINE FUNCTION My.F = (x: INT64 = 1) => x + @p EVALUATE My.F(2)", source_kind="Query")
    f, = doc.root.walk(Function, name="my.f")
    p = f.body.parameters[0]
    assert next(p.hints).text == "INT64" and p.default_value.text == "1"
    x, external, call = doc.root.walk(ReferenceUse)
    assert x.declaration == p and x.reference_kind == "Variable"
    assert external.reference_kind == "Parameter" and external.member.text == "p"
    assert call.name == "My.F" and call.declaration is None


def test_direct_query_roles():
    doc = dax.Document("EVALUATE {(1,2), (3,4)} ORDER BY [x] DESC START AT 1 EVALUATE {{5}}", source_kind="Query")
    a, b = doc.root.evaluations
    assert len(a.table.elements) == 2 and a.table.elements[1].elements[0].text == "3"
    assert next(a.order_by.items).direction.text == "DESC"
    assert next(a.start_at.expressions).text == "1"
    assert b.table.elements[0].text == "{5}" and b.order_by is None
    doc.update("EVALUATE {1} WITH VISUAL SHAPE AXIS 0 GROUP [a] TOTAL [b] ORDER BY [a] DESC BLANKS FIRST DENSIFY [d]")
    shape = next(doc.root.evaluations).shape
    axis, = shape.axes
    assert next(next(axis.groups).expressions).text == "[a]"
    assert next(next(axis.totals).expressions).text == "[b]"
    assert shape.densify.expression.text == "[d]"
