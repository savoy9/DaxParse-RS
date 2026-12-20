import pytest

import dax_parse as dax


def test_quoting_and_edits_use_original_utf16_coordinates():
    name = dax.quote_table_name("O'Brien")
    column = dax.quote_bracketed_name("😀]µ")
    literal = dax.quote_string_literal('"\n')
    assert (name, column, literal) == ("'O''Brien'", "[😀]]µ]", '"""\n"')
    source = f"/*😀*/ {name}{column} + {literal}"
    ref = dax.extract_references(source)[0]
    assert ref["qualifier"] == "O'Brien"
    assert ref["name"] == "😀]µ"
    assert dax.apply_edits(source, [(ref["start"], ref["length"], "[X]")]) == f"/*😀*/ [X] + {literal}"
    assert dax.apply_edits("a😀c", [(3, 1, "z"), (1, 0, "x"), (1, 0, "y")]) == "axy😀z"
    assert dax.apply_edits(source, []) == source


@pytest.mark.parametrize("edits", [
    [(2, 0, "x")], [(0, 2, "")], [(4, 1, "")], [(1, 2, ""), (0, 3, "")],
])
def test_edits_reject_split_surrogates_out_of_bounds_and_overlap(edits):
    with pytest.raises(ValueError):
        dax.apply_edits("a😀c", edits)


def test_invalid_names_and_malformed_input():
    for quote in [dax.quote_table_name, dax.quote_bracketed_name]:
        with pytest.raises(ValueError):
            quote("x\u2028y")
    with pytest.raises(ValueError, match="qualifier"):
        dax.rename_references("[a]", "Measure", "a", "b", qualifier="T")
    with pytest.raises(ValueError, match="kind"):
        dax.rename_references("[a]", "Invalid", "a", "b")
    with pytest.raises(UnicodeError):
        dax.validate("\ud800")
