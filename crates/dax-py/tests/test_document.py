from pathlib import Path

import pytest
import dax_parse as dax

fixtures = Path(__file__).resolve().parents[3] / "fixtures"


def test_document_lifetime():
    for row in (fixtures / "documents.tsv").read_text(encoding="utf8").splitlines():
        kind, source, expected = row.split("\t")
        doc = dax.Document(source, source_kind=kind)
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
