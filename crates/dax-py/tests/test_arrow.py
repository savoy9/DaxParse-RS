import gc
import struct
import weakref

import pyarrow as pa
import pytest

import dax_parse as dax


def test_contextual_query_arguments_match_scalar_references_and_analysis():
    source = ("DEFINE TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP [X] VAR x=1 "
              "EVALUATE /*😀*/ F(VAR.S(T[X]), T.INV.2T(x), ROWS COLUMNS, DESC BLANKS LAST)")
    column = pa.array([source, "EVALUATE F(ROWS ROWS)", None])
    assert dax.validate_arrow(column, "Query").field("valid").to_pylist() == [True, False, None]
    assert dax.extract_references_arrow(column, "Query")[0].as_py() == dax.extract_references(source, "Query")
    report = dax.analyze_arrow(column, ["calls", "l1", "l2"], "Query")[0].as_py()
    assert report["calls"] == 3 and report["fingerprint_error"] is None
    assert len(report["l1"]) == len(report["l2"]) == 16


@pytest.mark.parametrize("dtype", [pa.string(), pa.large_string()])
def test_strip_sliced_strings(dtype):
    values = pa.array(["offset", None, '/*😀*/"//x"', "1 --note\r\n+ 2", ""], type=dtype)
    result = dax.strip_comments_arrow(values.slice(1))
    assert result.type == dtype
    assert result.to_pylist() == [None, '"//x"', "1 \r\n+ 2", ""]
    result.validate(full=True)


@pytest.mark.parametrize("dtype", [pa.string(), pa.large_string()])
def test_validation_is_nullable_and_reports_utf16_diagnostics(dtype):
    column = pa.array(["skip", "1", None, '//😀\r\n"😀" + ', ""], type=dtype).slice(1)
    summary = dax.validate_arrow(column)
    summary.validate(full=True)
    assert pa.types.is_struct(summary.type)
    assert summary.field("valid").to_pylist() == [True, None, False, False]
    assert summary.field("error_count").to_pylist() == [0, None, 1, 1]
    assert summary[1].as_py() is None
    assert summary[0].as_py()["diagnostics"] == []
    assert summary[2].as_py()["diagnostics"] == [
        dict(code="DAXP1001", severity="Error", start=12, length=0)
    ]
    source = column[2].as_py()
    details = dax.format_diagnostics(source, summary[2].as_py()["diagnostics"], include_excerpt=True)
    assert details == [
        dict(code="DAXP1001", severity="Error", start=12, length=0, message="Expression expected.",
             line=2, column=7, end_line=2, end_column=7,
             excerpt=dict(start=0, text=source, highlight=dict(start=12, length=0)))
    ]
    assert summary.to_pylist() == [None if s is None else dax.validate(s) for s in column.to_pylist()]
    assert dax.validate_arrow(pa.array(["EVALUATE {1}"]), "Query")[0].as_py()["valid"]
    assert not dax.validate("EVALUATE {1}")["valid"]
    with pytest.raises(ValueError, match="source_kind"):
        dax.validate_arrow(pa.array([], type=dtype), "not a kind")


def test_references_are_typed_and_names_are_decoded():
    source = "VAR x = SUM('😃''s'[a]]b]) RETURN x + [Tax] + @p"
    result = dax.extract_references_arrow(pa.array([None, source, "42", "COUNTROWS(T)"]))
    result.validate(full=True)
    assert pa.types.is_list(result.type)
    assert pa.types.is_struct(result.type.value_type)
    assert result[0].as_py() is None
    refs = result[1].as_py()
    assert refs == dax.extract_references(source)
    assert [(r["kind"], r["name"]) for r in refs] == [
        ("Function", "SUM"), ("Column", "a]b"), ("Variable", "x"),
        ("Measure", "Tax"), ("Parameter", "p"),
    ]
    assert refs[1] == dict(kind="Column", name="a]b", qualifier="😃's", start=12, length=13)
    assert result[2].as_py() == []
    assert result[3].as_py()[1]["kind"] == "Table"


def test_rename_targets_only_references_and_preserves_inner_trivia():
    source = "SUM('Old'/*keep*/[a]) + [a] + SUM(T[a]) // [a]"
    values = pa.array([source, None, '"[a]"'], type=pa.large_string())
    result = dax.rename_references_arrow(values, "column", "A", "n]😀", qualifier="Old")
    assert result.type == pa.large_string()
    assert result.to_pylist() == [
        "SUM('Old'/*keep*/[n]]😀]) + [a] + SUM(T[a]) // [a]", None, '"[a]"',
    ]
    assert dax.rename_references(source, "Measure", "a", "b") == source.replace(" + [a]", " + [b]")
    assert dax.rename_references("COUNTROWS(T) + SUM(T[a])", "Table", "t", "O'B") == (
        "COUNTROWS('O''B') + SUM('O''B'[a])"
    )
    query = "DEFINE MEASURE T[Total] = [a] EVALUATE T"
    assert dax.rename_references(query, "Measure", "a", "b", source_kind="Query") == (
        "DEFINE MEASURE T[Total] = [b] EVALUATE T"
    )
    with pytest.raises(ValueError, match="row 1.*DAXP"):
        dax.rename_references_arrow(pa.array(["[a]", "1 +"]), "Measure", "a", "b")


@pytest.mark.parametrize("kind,source", [
    ("Expression", "VAR Sales2=1 RETURN COUNTROWS(Sales)"),
    ("Query", "DEFINE VAR Sales2={1} EVALUATE Sales"),
    ("UdfBody", "(Sales2) => COUNTROWS(Sales)"),
])
def test_table_rename_rejects_local_capture(kind, source):
    with pytest.raises(ValueError, match="visible local"):
        dax.rename_references(source, "Table", "Sales", "sales2", kind)
    with pytest.raises(ValueError, match="row 1.*visible local"):
        dax.rename_references_arrow(pa.array([None, source]), "Table", "Sales", "sales2", kind)


def test_table_rename_allows_qualifiers_and_out_of_scope_locals():
    source = "VAR Sales2=COUNTROWS(Sales) RETURN Sales[Units]"
    assert dax.rename_references(source, "Table", "Sales", "Sales2") == (
        "VAR Sales2=COUNTROWS('Sales2') RETURN 'Sales2'[Units]"
    )


class CapsuleOnly:
    def __init__(self, data):
        self.data = data

    def __arrow_c_array__(self, requested_schema=None):
        return self.data.__arrow_c_array__()


class StreamOnly:
    def __init__(self, data):
        self.data = data

    def __arrow_c_stream__(self, requested_schema=None):
        return self.data.__arrow_c_stream__()


@pytest.mark.parametrize("op", [
    dax.validate_arrow, dax.extract_references_arrow, dax.strip_comments_arrow,
    lambda a: dax.rename_references_arrow(a, "Measure", "x", "y"),
])
@pytest.mark.parametrize("dtype", [pa.string(), pa.large_string(), pa.string_view()])
def test_protocol_ownership_and_nulls(op, dtype):
    # Include a non-inline view and a slice not aligned to a bitmap byte.
    values = ["skip", None, "/* sufficiently long 😀 */ [x]", "1", None, "[x]", None, "1", None, "1"]
    source = pa.array(values, type=dtype).slice(1)
    expected = source.is_null().to_pylist()
    result = op(CapsuleOnly(source))
    stream = op(StreamOnly(pa.chunked_array([source.slice(0, 2), source.slice(2)])))
    del source
    gc.collect()
    result.validate(full=True)
    stream.validate(full=True)
    assert result.is_null().to_pylist() == expected
    assert [len(c) for c in stream.chunks] == [2, 7]
    assert stream.to_pylist() == result.to_pylist()
    assert op(pa.array([], type=dtype)).type == result.type
    empty = op(pa.chunked_array([], type=dtype))
    assert empty.type == result.type and empty.num_chunks == 0
    assert op(pa.array([None, None], type=dtype)).to_pylist() == [None, None]
    with pytest.raises(TypeError):
        op(pa.array([42]))
    with pytest.raises(TypeError):
        op(["[x]"])


def test_warning_and_depth_limits_and_lexical_recovery():
    warning = dax.validate_arrow(pa.array(["(x: Mystery) => x"]), "UdfBody")[0].as_py()
    assert warning["valid"] and warning["warning_count"] == 1
    assert warning["diagnostics"][0]["code"] == "DAXP1063"
    deep = pa.array(["1+" * 50_000 + "1", "1^" * 10_000 + "1", '"unfinished', "1"])
    summary = dax.validate_arrow(deep).to_pylist()
    assert [s["valid"] for s in summary] == [True, False, False, True]
    assert summary[1]["diagnostics"][0]["code"] == "DAXP1007"
    assert summary[2]["diagnostics"][0]["code"] == "DAXL1002"
    assert dax.strip_comments_arrow(deep).equals(deep)
    oversized = "//" + "x" * 1_048_576 + "\n// tail"
    with pytest.raises(ValueError, match="row 1.*DAXL1007"):
        dax.strip_comments_arrow(pa.array(["//ok", oversized]))
    with pytest.raises(ValueError, match="DAXL1007"):
        dax.strip_comments(oversized)


@pytest.mark.parametrize("dtype", [pa.string(), pa.large_string(), pa.string_view()])
def test_undefined_null_payloads_are_not_interpreted_as_utf8(dtype):
    validity = pa.py_buffer(b"\x05")
    if dtype == pa.string_view():
        views = struct.pack("<i12si12si12s", 1, b"2", 1, b"\xff", 1, b"1")
        buffers = [validity, pa.py_buffer(views)]
    else:
        offsets = struct.pack("<4i" if dtype == pa.string() else "<4q", 0, 1, 2, 3)
        buffers = [validity, pa.py_buffer(offsets), pa.py_buffer(b"2\xff1")]
    source = pa.Array.from_buffers(dtype, 3, buffers).slice(1)
    source.validate(full=True)
    assert dax.strip_comments_arrow(CapsuleOnly(source)).to_pylist() == [None, "1"]
    assert dax.validate_arrow(source).field("valid").to_pylist() == [None, True]


def test_masked_view_with_external_data_survives_normalization():
    text = "/* external data */ [a]"
    source = pa.array(["skip", None, text], type=pa.string_view())
    memoryview(source.buffers()[1]).cast("B")[16:32] = struct.pack("<i12s", 1, b"\xff")
    source = source.slice(1)
    source.validate(full=True)
    assert dax.strip_comments_arrow(source).to_pylist() == [None, " [a]"]
    assert dax.rename_references_arrow(source, "Measure", "a", "b").to_pylist() == [
        None, "/* external data */ [b]",
    ]
    assert source.to_pylist() == [None, text]


@pytest.mark.parametrize("offset", [0, 8])
@pytest.mark.parametrize("op", [
    dax.validate_arrow, dax.extract_references_arrow,
    lambda a: dax.validate_arrow(a).field("diagnostics"),
])
def test_nullable_result_does_not_pin_input_buffers(op, offset):
    class Payload(bytearray):
        pass

    data = Payload(b"1" + b" " * 100_000)
    owner = weakref.ref(data)
    offsets = [0] * (offset + 2) + [1, len(data)]
    source = pa.Array.from_buffers(pa.string(), offset + 3, [
        pa.py_buffer(bytes(offset // 8) + b"\x06"),
        pa.py_buffer(struct.pack(f"<{len(offsets)}i", *offsets)), pa.py_buffer(data),
    ]).slice(offset, 2)
    result = op(source)
    del data, source
    gc.collect()
    assert owner() is None
    assert result.is_null().to_pylist() == [True, False]


@pytest.mark.parametrize("source", ["[a]/**/-/**/-1", "VAR/**/x = 1 RETURN/**/x", '"a"/**/"b"'])
def test_stripping_cannot_fuse_tokens(source):
    with pytest.raises(ValueError, match="token"):
        dax.strip_comments_arrow(pa.array([source]))
    with pytest.raises(ValueError, match="token"):
        dax.strip_comments(source)


@pytest.mark.parametrize("kind,source", [
    ("Measure", "DEFINE MEASURE T[a] = 1 EVALUATE {[a]}"),
    ("Measure", "DEFINE MEASURE T[b] = 1 EVALUATE {[a]}"),
    ("Table", "DEFINE TABLE A = {1} EVALUATE A"),
    ("Table", "DEFINE MEASURE 'a'[m] = 1 EVALUATE {A[m]}"),
    ("Column", "DEFINE COLUMN T[a] = 1 EVALUATE {T[a]}"),
    ("Column", "DEFINE MEASURE T[a] = 1 EVALUATE {T[a]}"),
    ("Column", "DEFINE COLUMN T[b] = 1 EVALUATE {T[a]}"),
])
def test_rename_rejects_conflicts_with_local_definitions(kind, source):
    with pytest.raises(ValueError, match="query-local"):
        dax.rename_references_arrow(pa.array([source]), kind, "a", "b", "Query")


@pytest.mark.parametrize("target", ["MEASURE [a]", "COLUMN [b]"])
def test_rename_rejects_unqualified_targets_before_checking_conflicts(target):
    source = f"DEFINE {target} = 1 EVALUATE {{T[a]}}"
    with pytest.raises(ValueError, match="DAXP1207"):
        dax.rename_references_arrow(pa.array([source]), "Column", "a", "b", "Query")


@pytest.mark.parametrize("qualifier", [None, "t"])
def test_rename_cannot_change_a_column_created_by_a_local_table(qualifier):
    source = """DEFINE TABLE 'T' = ROW("a", 42) EVALUATE T ORDER BY t[a]"""
    with pytest.raises(ValueError, match="query-local"):
        dax.rename_references(source, "Column", "a", "b", "Query", qualifier=qualifier)
    other = source.replace("t[a]", "Other[a]")
    assert dax.rename_references(other, "Column", "a", "b", "Query") == other.replace("[a]", "[b]")


@pytest.mark.parametrize("source,old", [
    ("DATESINPERIOD('Date'[Date], MAX('Date'[Date]), -1, MONTH)", "Month"),
    ('DATATABLE("Amount", CURRENCY, {{1}})', "Currency"),
    ("TOPN(1, T, [m], ASC)", "asc"),
    ("RANKX(T, [m], , DESC, Dense)", "dense"),
    ("WINDOW(1, ABS, 0, REL, T)", "rel"),
])
def test_table_rename_rejects_ambiguous_bare_keyword_arguments(source, old):
    with pytest.raises(ValueError, match="ambiguous"):
        dax.rename_references_arrow(pa.array([source]), "Table", old, "New")
    quoted = f"COUNTROWS('{old}') + SUM('{old}'[a])"
    assert dax.rename_references(quoted, "Table", old, "New") == "COUNTROWS('New') + SUM('New'[a])"


def test_rename_checks_expansion_before_materializing_the_result():
    replacement = "x" * 1_000_000
    source = "+".join(["[a]"] * 2200)
    with pytest.raises(ValueError, match="row 1.*byte limit"):
        dax.rename_references_arrow(pa.array([None, source]), "Measure", "a", replacement)
    with pytest.raises(ValueError, match="byte limit"):
        dax.rename_references(source + "+" + source, "Measure", "a", replacement)


@pytest.mark.parametrize("dtype", [pa.string(), pa.large_string(), pa.string_view()])
def test_large_sliced_batch_matches_small_chunks(dtype):
    rows = [None, "[a]", "/*😀*/ SUM('😃'[x]) + [a]", "42", "[a] // note", '"--"']
    column = pa.array(rows * 1400, type=dtype).slice(1, 8393)
    for op in (
        dax.validate_arrow, dax.extract_references_arrow, dax.strip_comments_arrow,
        lambda a: dax.rename_references_arrow(a, "Measure", "a", "longer]😃"),
    ):
        result = op(column)
        result.validate(full=True)
        expected = pa.concat_arrays([op(column.slice(i, 997)) for i in range(0, len(column), 997)])
        assert result.equals(expected)

    invalid = pa.array([None, "1 +", '"😃" + ', "1"] * 2050, type=dtype)
    report = dax.validate_arrow(invalid)
    report.validate(full=True)
    assert report.field("diagnostics").is_null().equals(invalid.is_null())
    assert report.to_pylist() == [None, dax.validate("1 +"), dax.validate('"😃" + '),
                                  dax.validate("1")] * 2050


def test_large_transform_reports_first_failure_in_original_chunk_coordinates():
    rows = ["[a]"] * 8193
    rows[4200] = rows[8000] = "VAR/**/x = 1 RETURN x"
    with pytest.raises(ValueError, match="row 4200: .*tokens"):
        dax.strip_comments_arrow(pa.array(rows))
    rows[4200] = rows[8000] = "1 +"
    with pytest.raises(ValueError, match="row 4200: DAXP"):
        dax.rename_references_arrow(pa.array(rows), "Measure", "a", "b")


def test_comment_free_shortcut_preserves_text_and_lexer_limits():
    rows = ["", "\ufeff[😀]\r\n \t", '"unfinished', "@\x00", "x - / *", '"/* -- //"',
            " " * 999_999, "x" * 1_048_576]
    assert dax.strip_comments_arrow(pa.array(rows)).to_pylist() == [dax.strip_comments(s) for s in rows]
    for text, code in [("+" * 1_000_001, "DAXL1008"), ("x" * 1_048_577, "DAXL1007")]:
        with pytest.raises(ValueError, match=f"row 1: {code}"):
            dax.strip_comments_arrow(pa.array(["ok", text]))


def test_column_hosts_are_reset_between_query_rows():
    queries = ["EVALUATE {T[a]}", "DEFINE COLUMN T[b] = 1 EVALUATE {Other[a]}"]
    result = dax.rename_references_arrow(pa.array(queries), "Column", "a", "b", "Query")
    assert result.to_pylist() == [s.replace("[a]", "[b]") for s in queries]
