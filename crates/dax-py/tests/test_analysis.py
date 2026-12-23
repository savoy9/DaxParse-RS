import pytest
import dax_parse as dax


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
