"""DAX syntax operations for Python and Arrow string arrays."""

from . import _native
from .document import Document, _catalog, apply_edits_in_span
from .syntax import DocumentError
from ._native import (
    apply_edits,
    diagnostic_catalog,
    quote_bracketed_name,
    quote_string_literal,
    quote_table_name,
    strip_comments,
)

_defaults = {entry["code"]: entry for entry in diagnostic_catalog()}


def format_diagnostics(source, diagnostics, *, include_excerpt=False):
    """Enrich diagnostics from validate or an Arrow row using the original source."""
    entries = []
    spans = []
    for issue in diagnostics:
        entry = _defaults.get(issue["code"])
        if entry is None or entry["severity"] != issue["severity"]:
            raise ValueError("unknown diagnostic code or severity")
        entries.append(entry)
        spans.append((issue["start"], issue["length"]))
    try:
        locations = _native.diagnostic_locations(source, spans, include_excerpt)
    except OverflowError as error:
        # PyO3 rejects integers outside u32 before Rust can validate the range.
        raise ValueError("invalid UTF-16 diagnostic range") from error
    return [
        dict(entry, start=start, length=length, **location)
        for entry, (start, length), location in zip(entries, spans, locations)
    ]


def _normalize_nulls(array):
    """Arrow permits undefined null payloads; Rust validates every UTF-8 slot."""
    import pyarrow as pa
    import pyarrow.compute as pc

    array.validate(full=True)
    if array.type == pa.string_view():
        # Arrow 16 cannot construct views with variadic buffers via from_buffers.
        # Concatenation gives us private descriptors and retains external data.
        result = pa.concat_arrays([array])
        validity, descriptors, *_ = result.buffers()
        original = array.buffers()[1]
        if (result.offset or not descriptors.is_mutable or
                original.address <= descriptors.address < original.address + original.size):
            raise ValueError("expected independent Arrow string_view descriptors")
        views = pa.Array.from_buffers(pa.binary(16), len(result), [validity, descriptors])
        clean = pc.fill_null(views, bytes(16))
        memoryview(descriptors)[:] = memoryview(clean.buffers()[1])
        return result
    mask = pc.if_else(array.is_valid(), True, None)
    return array.filter(mask, null_selection_behavior="emit_null")


def _map(array, operation, *args):
    import pyarrow as pa

    def run(chunk):
        try:
            return operation(chunk, *args)
        except pa.ArrowException:
            if not chunk.null_count or chunk.type not in (pa.string(), pa.large_string(), pa.string_view()):
                raise
            return operation(_normalize_nulls(chunk), *args)

    if hasattr(array, "__arrow_c_array__"):
        # Acquire a foreign capsule once, even if a checked import needs normalization.
        return run(array if isinstance(array, pa.Array) else pa.array(array))
    if not hasattr(array, "__arrow_c_stream__"):
        raise TypeError("expected an Arrow array or Arrow column stream")
    column = array if isinstance(array, pa.ChunkedArray) else pa.chunked_array(array)
    if not column.num_chunks:
        result = operation(pa.array([], type=column.type), *args)
        return pa.chunked_array([], type=result.type)
    return pa.chunked_array([run(chunk) for chunk in column.chunks])


def strip_comments_arrow(array):
    """Remove only DAX comment trivia, preserving all other text and nulls."""
    return _map(array, _native.strip_comments_arrow)


def format(source, source_kind="Expression", *, allow_leading_equals=False, max_depth=256,
           line_width=100, compact_parentheses=False, leading_commas=False, known_functions=()):
    """Format a complete DAX source or raise SyntaxError with UTF-16 diagnostics."""
    doc = Document(source, source_kind=source_kind, allow_leading_equals=allow_leading_equals,
                   max_depth=max_depth)
    return doc.format(line_width=line_width, compact_parentheses=compact_parentheses,
                      leading_commas=leading_commas, known_functions=known_functions)


def validate(source, source_kind="Expression"):
    """Return validity, error and warning counts, and UTF-16 diagnostics."""
    return _native.validate(source, source_kind)


def validate_arrow(array, source_kind="Expression"):
    """Validate a string column, returning a nullable struct per row."""
    return _map(array, _native.validate_arrow, source_kind)


def analyze_arrow(array, fields, source_kind="Expression", *, catalog=None, home_table=None):
    """Return status, diagnostics and selected analysis fields per row.

    With occurrences selected, catalog and home_table have the same
    candidate-only meaning as in analysis.occurrences(), for all chunks.
    masked_text hides literals and comments for display, not identifiers or other fields.
    """
    if isinstance(fields, (str, bytes)):
        raise TypeError("expected a sequence of field names")
    lookup = _catalog(catalog, home_table)
    return _map(array, _native.analyze_arrow, source_kind, list(fields), lookup)


def extract_references(source, source_kind="Expression"):
    """Return syntax-only references in source order, with UTF-16 spans."""
    return _native.extract_references(source, source_kind)


def extract_references_arrow(array, source_kind="Expression"):
    """Return a nullable list of reference structs for each input."""
    return _map(array, _native.extract_references_arrow, source_kind)


def rename_references(source, kind, old_name, new_name, source_kind="Expression", *, qualifier=None):
    """Rename table, column or measure references in a valid source."""
    return _native.rename_references(source, kind, old_name, new_name, source_kind, qualifier)


def rename_references_arrow(array, kind, old_name, new_name, source_kind="Expression", *, qualifier=None):
    """Rename and revalidate a column of DAX, preserving trivia."""
    return _map(array, _native.rename_references_arrow, kind, old_name, new_name, source_kind, qualifier)
