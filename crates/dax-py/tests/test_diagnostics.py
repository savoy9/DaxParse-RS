import csv
from pathlib import Path
import re

import pytest

import dax_parse as dax


def test_catalog_matches_pinned_defaults():
    root = Path(__file__).parents[3]
    fixture = root / "fixtures" / "messages.tsv"
    if (root / "PKG-INFO").is_file() and not fixture.exists():
        pytest.skip("the oracle catalog is only distributed with the repository")
    with fixture.open(encoding="utf-8") as catalog:
        pinned = list(csv.DictReader(catalog, delimiter="\t"))
    defaults = dax.diagnostic_catalog()
    assert defaults[:len(pinned)] == pinned
    assert [d["code"] for d in defaults[len(pinned):]] == ["DAXP1207", "DAXP1208", "DAXP1209"]


def test_catalog_is_detached_and_warnings_keep_their_severity():
    snapshot = dax.diagnostic_catalog()
    assert len(snapshot) == 47
    warning = next(d for d in snapshot if d["code"] == "DAXP1063")
    warning["message"] = "changed"
    source = "(x: Mystery) => x"
    result = dax.validate(source, "UdfBody")
    assert result["valid"]
    assert dax.format_diagnostics(source, result["diagnostics"]) == [
        dict(code="DAXP1063", severity="Warning", message="Unrecognized parameter type hint.",
             start=4, length=7, line=1, column=5, end_line=1, end_column=12, excerpt=None)
    ]
    assert next(d for d in dax.diagnostic_catalog() if d["code"] == "DAXP1063")["message"] != "changed"


def position(encoded, offset):
    prefix = encoded[:2 * offset].decode("utf-16-le")
    lines = re.split(r"\r\n|[\r\n\u0085\u2028\u2029]", prefix)
    return len(lines), len(lines[-1].encode("utf-16-le")) // 2 + 1


@pytest.mark.parametrize("sample", [
    "VAR Revenue = SUM(Sales[Amount])\r\nDIVIDE(Revenue, [Orders])",
    'IF("😀", F(😀, "oops\r\nλ',
    "SUM('Sales😀'[Amount]) + ",
    "/*a\r\nb\u0085\u2028\u2029😀",
])
def test_all_scalar_prefixes_keep_order_eof_and_utf16_ranges(sample):
    messages = {d["code"]: d["message"] for d in dax.diagnostic_catalog()}
    for cursor in range(len(sample) + 1):
        source = sample[:cursor]
        encoded = source.encode("utf-16-le")
        raw = dax.validate(source)["diagnostics"]
        expected = []
        for issue in raw:
            start, length = issue["start"], issue["length"]
            line, column = position(encoded, start)
            end_line, end_column = position(encoded, start + length)
            message = messages[issue["code"]]
            left = max(0, start - 40)
            text = encoded[2 * left:2 * (start + length + 40)].decode("utf-16-le")
            excerpt = dict(start=left, text=text, highlight=dict(start=start - left, length=length))
            expected.append(dict(issue, message=message, line=line, column=column,
                                 end_line=end_line, end_column=end_column, excerpt=excerpt))
        assert dax.format_diagnostics(source, raw, include_excerpt=True) == expected
        assert raw == dax.validate(source)["diagnostics"]


def test_bounded_excerpt_rounds_both_cuts_inward_without_truncating_original_span():
    source = '😀' + ' ' * 39 + '"' + 'x' * 118 + '😀'
    raw = dax.validate(source)["diagnostics"]
    details = dax.format_diagnostics(source, raw, include_excerpt=True)
    issue = next(d for d in details if d["code"] == "DAXL1002")
    assert issue["length"] == 121
    assert issue["excerpt"] == dict(start=2, text=source[1:-1], highlight=dict(start=39, length=119))


@pytest.mark.parametrize("override", [
    dict(start=-1), dict(length=-1), dict(start=2**32), dict(length=2**32),
    dict(start=1, length=0), dict(length=1), dict(length=3), dict(start=1, length=0xffffffff),
    dict(code="unknown"), dict(severity="Warning"),
])
def test_format_rejects_invalid_ranges_and_unexpected_defaults(override):
    issue = dict(code="DAXL1001", severity="Error", start=0, length=2)
    with pytest.raises(ValueError):
        dax.format_diagnostics("😀", [dict(issue, **override)])
