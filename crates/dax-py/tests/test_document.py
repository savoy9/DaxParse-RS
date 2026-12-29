from pathlib import Path

import pytest
import dax_parse as dax
from dax_parse.syntax import Call, ReferenceUse, Variation, Membership, Binary

fixtures = Path(__file__).resolve().parents[3] / "fixtures"


def test_contextual_query_syntax():
    from dax_parse.syntax import AxisPair, SortDirection, TableDefinition
    source = ('DEFINE TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP [X] VAR a=1 '
              'EVALUATE /*😀*/ T.INV.2T(VAR.P(T[X]), rows COLUMNS, DESC blanks FIRST)')
    doc = dax.Document(source, source_kind="Query", strict=True)
    assert dax.validate(source, source_kind="Query")["valid"]
    assert next(doc.root.walk(TableDefinition)).shape.text.endswith("[X]")
    axes, = doc.root.walk(AxisPair)
    order, = doc.root.walk(SortDirection)
    assert axes.rows_first and order.descending and order.blanks_first
    call, = doc.root.walk(Call, name="T.INV.2T")
    assert call.callee.span == (source.index("T.INV") + 1, 8)
    assert call.arguments[1].expression == axes
    assert [r["name"] for r in doc.references()] == ["T", "X", "T.INV.2T", "VAR.P", "X"]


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
    broken = dax.Document("..Foo()").root
    assert not list(broken.walk(Call, name="Foo"))
    call, = broken.walk(Call, name="..foo")
    for search in (broken.walk, call.ancestors):
        with pytest.raises(ValueError) as exc:
            search(Call, name="\udfff")
        assert exc.value.code == "InvalidInput"
    for source, states in [("F()", []), ("F(1,,3)", ["Present", "Omitted", "Present"]),
                           ("F(1 2,3)", ["Recovered", "Present"]), ("F(1 2)", ["Recovered"]),
                           ("F(1 2", ["Recovered"]), ("F(1 2,3", ["Recovered", "Present"]),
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
    doc.update("DEFINE VAR x=1 WITH VISUAL SHAPE AXIS 0 GROUP [a] EVALUATE {x} garbage EVALUATE {2}")
    assert [n.text for n in doc.root.statements] == ["EVALUATE {x}", "garbage", "EVALUATE {2}"]


def test_splice_matrix():
    for line in (fixtures / "splices.tsv").read_text(encoding="utf8").splitlines():
        source, start, count, items, expected = line.split("\t")
        doc = dax.Document(source)
        slots = next(doc.root.walk(Call)).arguments
        try:
            edit = slots.splice(int(start), int(count), items.split("|") if items else [])
        except ValueError as exc:
            assert exc.code == expected, line
        else:
            doc.apply_edits([edit])
            assert doc.source == expected


class Interleaved(dax.Document):
    update_on_read = False

    @property
    def revision(self):
        value = super().revision
        if self.update_on_read:
            self.update_on_read = False
            self.update("G(9)")
        return value


def test_derived_view_keeps_its_parent_revision():
    doc = Interleaved("F(1)")
    call = next(doc.root.walk(Call))
    doc.update_on_read = True
    with pytest.raises(dax.DocumentError) as exc:
        doc.apply_edits([call.arguments.splice(0, 1, ["2"])])
    assert exc.value.code == "StaleRevision"
    assert doc.source == "G(9)" and doc.revision == 1


def test_commit_checks_the_packed_revision():
    doc = Interleaved("F(1)")

    def edits():
        yield next(doc.root.walk(Call)).arguments.splice(0, 1, ["2"])
        # Simulate an update just after Python reads the revision for validation.
        doc.update_on_read = True

    with pytest.raises(dax.DocumentError) as exc:
        doc.apply_edits(edits())
    assert exc.value.code == "StaleRevision"
    assert doc.source == "G(9)" and doc.revision == 1


def test_invalid_edit_collections():
    doc = dax.Document("F(1)")
    args = next(doc.root.walk(Call)).arguments
    for action in (lambda: doc.apply_edits(None), lambda: args.splice(0, 0, None),
                   lambda: dax.apply_edits_in_span("abc", (0, 3), None, "Both")):
        with pytest.raises(ValueError) as exc:
            action()
        assert exc.value.code == "InvalidInput"


def test_splice_reservations():
    doc = dax.Document("F()+G()")
    f, g = (c.arguments.splice(0, 0, [str(i)]) for i, c in enumerate(doc.root.walk(Call), 1))
    with pytest.raises(ValueError) as exc:
        doc.apply_edits([g, (2, 0, "3"), f])
    assert exc.value.code == "Conflict"
    doc.apply_edits([g, (3, 0, " "), (2, 0, ""), f, (1, 0, " ")])
    assert doc.source == "F (1) +G(2)"
    doc.update('F("😀")')
    splice = next(doc.root.walk(Call)).arguments.splice(0, 0, ["1"])
    for raw in [(2, 99, "x"), (4, 0, "x"), (2, 2, "x")]:
        with pytest.raises(ValueError) as exc:
            doc.apply_edits([splice, raw])
        assert exc.value.code == "InvalidRange"
    assert doc.source == 'F("😀")'


def test_transaction():
    doc = dax.Document("DIVIDE([Net], [Units], /* keep */ 0)")
    call = next(doc.root.walk(Call))
    fallback = call.arguments[2].expression
    edit = fallback.replace_with("BLANK()")
    with pytest.raises(dax.DocumentError) as exc:
        doc.snapshot().apply_edits([edit])
    assert exc.value.code == "ForeignDocument"
    doc.apply_edits([edit])
    assert doc.source == "DIVIDE([Net], [Units], /* keep */ BLANK())"
    with pytest.raises(dax.DocumentError) as exc:
        doc.apply_edits([(0, 1, ""), edit])
    assert exc.value.code == "StaleRevision" and doc.revision == 1
    doc.update("F(1,,3)")
    slots = next(doc.root.walk(Call)).arguments
    with pytest.raises(ValueError) as exc:
        doc.apply_edits([slots.splice(0, 1, []), slots.splice(2, 1, [])])
    assert exc.value.code == "Conflict" and doc.source == "F(1,,3)"
    doc.apply_edits([slots.splice(1, 0, []), (1, 0, "")])
    doc.apply_edits([slots[0].replace_with(slots[2].text), (2, 0, "+"), (2, 0, "-")])
    assert doc.source == "F(+-3,,3)"
    doc.apply_edits([doc.root.replace_with("F(")])
    assert not doc.is_valid and doc.diagnostics == dax.Document("F(").diagnostics
    edits = [(1, 0, "L"), (2, 0, "R")]
    for policy, expected in zip(["Neither", "Start", "End", "Both"], ["b", "Lb", "bR", "LbR"]):
        assert dax.apply_edits_in_span("abc", (1, 1), edits, policy) == expected
    assert dax.apply_edits_in_span("abc", (1, 0), edits, "Both") == "L"
