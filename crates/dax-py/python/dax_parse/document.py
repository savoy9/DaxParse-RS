"""Owning syntax documents. Offsets in records and edits are UTF-16 units."""
from typing import NamedTuple

from . import _native
from .syntax import _node, _token, DocumentError, Edit, NodeView


def _error(code, message, cls=ValueError):
    error = cls(message)
    error.code = code
    return error


def _source(value):
    if not isinstance(value, str):
        raise _error("InvalidInput", "expected a string")
    return value


def _items(values):
    if isinstance(values, (str, bytes)):
        raise _error("InvalidInput", "expected a collection, not text")
    try:
        return iter(values)
    except TypeError as exc:
        raise _error("InvalidInput", "expected an iterable") from exc


def _catalog(catalog, home_table):
    if catalog is None:
        if home_table is not None:
            raise _error("InvalidOptions", "home_table requires catalog")
        return None
    if isinstance(catalog, (str, bytes, bytearray, memoryview)):
        raise _error("InvalidInput", "expected a sequence of field tuples")
    return _native.Catalog(catalog, home_table)


def _range(start, length):
    if (type(start) is not int or type(length) is not int or min(start, length) < 0
            or start + length > 0xffffffff):
        raise _error("InvalidRange", "expected a UTF-16 range")
    return start, length


def _raw(edit):
    if not isinstance(edit, tuple) or len(edit) != 3:
        raise _error("InvalidInput", "expected (start, length, replacement)")
    start, length, replacement = edit
    return (*_range(start, length), _source(replacement))


def _native_error(exc):
    if isinstance(exc, UnicodeError):
        return _error("InvalidInput", "unpaired surrogate")
    code = str(exc)
    if code not in ("InvalidOptions", "Conflict", "LimitExceeded", "UnsupportedSplice"):
        code = "InvalidRange"
    return _error(code, str(exc))


def apply_edits_in_span(source, span, edits, ownership):
    """Render just the selected UTF-16 range with explicit insertion ownership."""
    batch = [_raw(edit) for edit in _items(edits)]
    if not isinstance(span, tuple) or len(span) != 2:
        raise _error("InvalidRange", "expected (start, length)")
    selection = _range(*span)
    if ownership not in ("Neither", "Start", "End", "Both"):
        raise _error("InvalidOptions", "invalid insertion ownership")
    _source(source)
    try:
        return _native.apply_edits_in_span(source, selection, batch, ownership)
    except (ValueError, OverflowError) as exc:
        raise _native_error(exc) from exc


class _Options(NamedTuple):
    source_kind: str
    allow_leading_equals: bool
    max_depth: int


class Document:
    """A recovered parse. Strictness checks construction only, not later updates."""
    __slots__ = ("_handle", "_options")

    def __init__(self, source, *, source_kind="Expression", allow_leading_equals=False,
                 max_depth=256, strict=False):
        if hasattr(self, "_handle"):
            raise _error("InvalidInput", "use update to replace an existing document")
        if (not isinstance(source_kind, str) or type(allow_leading_equals) is not bool
                or type(strict) is not bool or type(max_depth) is not int or not 0 <= max_depth <= 256):
            raise _error("InvalidOptions", "invalid document options")
        _source(source)
        try:
            handle = _native.Document(source, source_kind, allow_leading_equals, max_depth)
        except UnicodeError as exc:
            raise _error("InvalidInput", "unpaired surrogate") from exc
        except OverflowError as exc:
            raise _error("LimitExceeded", str(exc)) from exc
        except ValueError as exc:
            raise _error("InvalidOptions", str(exc)) from exc
        if strict and not handle.is_valid:
            error = _error("SyntaxRejected", "DAX contains syntax errors", SyntaxError)
            error.diagnostics = handle.diagnostics
            raise error
        self._handle = handle
        self._options = _Options(handle.source_kind, allow_leading_equals, max_depth)

    @property
    def options(self):
        return self._options

    @property
    def source(self):
        return self._handle.source

    @property
    def revision(self):
        return self._handle.revision

    @property
    def is_valid(self):
        return self._handle.is_valid

    @property
    def diagnostics(self):
        return self._handle.diagnostics

    @property
    def root(self):
        return _node(self, *self._handle.root())

    def token_at(self, offset):
        if type(offset) is not int:
            raise _error("InvalidRange", "expected a UTF-16 offset")
        try:
            return _token(self, *self._handle.token_at(offset))
        except (OverflowError, ValueError) as exc:
            raise _error("InvalidRange", "invalid UTF-16 offset") from exc

    def references(self):
        return self._handle.references()

    def format(self, *, line_width=100, compact_parentheses=False, leading_commas=False,
               known_functions=()):
        """Return checked DAX text without changing this revision or its views."""
        if (type(line_width) is not int or not 0 <= line_width <= 0xffffffff
                or type(compact_parentheses) is not bool or type(leading_commas) is not bool):
            raise _error("InvalidOptions", "invalid formatting options")
        revision = self.revision
        names = [_source(name) for name in _items(known_functions)]
        try:
            return self._handle.format(revision, line_width, compact_parentheses, leading_commas, names)
        except UnicodeError as exc:
            raise _error("InvalidInput", "unpaired surrogate") from exc

    def cursor(self, offset):
        from .editor import Cursor
        _range(offset, 0)
        try:
            return Cursor(self, offset)
        except (OverflowError, ValueError) as exc:
            raise _error("InvalidRange", "invalid UTF-16 offset") from exc

    def explain(self, index, *, group=False):
        from .editor import Explanation
        _range(index, 0)
        if type(group) is not bool:
            raise _error("InvalidOptions", "expected a boolean")
        try:
            return Explanation._read(self._handle.explain(index, group))
        except ValueError as exc:
            raise _error("InvalidRange", "invalid diagnostic index") from exc

    def correction(self, index):
        from .editor import Proposal
        _range(index, 0)
        revision = self.revision
        try:
            return Proposal._read(self, revision, self._handle.correction(revision, index))
        except ValueError as exc:
            raise _error("InvalidRange", "invalid diagnostic index") from exc

    def analysis(self):
        """Open lazy analysis of this revision, or return None for trivia alone."""
        status, revision, diagnostics = self._handle.analysis_status()
        if status == "Empty":
            return None
        if status == "Invalid":
            error = _error("SyntaxRejected", "DAX contains syntax errors", SyntaxError)
            error.diagnostics = diagnostics
            raise error
        return _Analysis(self, revision)

    def apply_edits(self, edits):
        revision = self.revision
        batch = []
        for item in _items(edits):
            if isinstance(item, Edit):
                edit, guard = item._unpack(self._handle, revision)
            else:
                edit, guard = _raw(item), None
            batch.append((*edit, guard))
        if revision != self.revision:
            raise DocumentError("StaleRevision")
        try:
            self._handle.apply(revision, batch)
        except (ValueError, OverflowError) as exc:
            raise _native_error(exc) from exc

    def snapshot(self):
        other = object.__new__(Document)
        other._handle = self._handle.snapshot()
        other._options = self._options
        return other

    def update(self, source):
        _source(source)
        try:
            self._handle.update(source)
        except UnicodeError as exc:
            raise _error("InvalidInput", "unpaired surrogate") from exc
        except OverflowError as exc:
            raise _error("LimitExceeded", str(exc)) from exc


class _Analysis:
    __slots__ = ("_doc", "_revision")

    def __init__(self, doc, revision):
        self._doc, self._revision = doc, revision

    def release(self):
        """Evict this revision's shared indexes; subsequent reads rebuild lazily."""
        self._doc._handle.release_analysis(self._revision)

    def outputs(self):
        return [dict(id=i, start=s, length=n)
                for i, s, n in self._doc._handle.outputs(self._revision)]

    def declarations(self):
        return self._doc._handle.declarations(self._revision)

    def occurrences(self, *, catalog=None, home_table=None):
        """Return syntax uses, optionally with field-list candidates, not bindings.

        catalog is a sequence of (table, name, "Column" or "Measure") tuples.
        home_table enables bare column candidates. Only a single candidate
        has a catalog_index; it points into the supplied sequence.
        """
        if (catalog is not None or home_table is not None) and self._revision != self._doc.revision:
            raise DocumentError("StaleRevision")
        lookup = _catalog(catalog, home_table)
        return self._doc._handle.occurrences(self._revision, lookup)

    def _key(self, node):
        if not isinstance(node, NodeView):
            raise TypeError("expected a syntax node")
        if node._doc is not self._doc:
            raise DocumentError("ForeignDocument")
        node._check()
        return node._id

    def visible(self, at):
        return self._doc._handle.visible(self._revision, self._key(at))

    def graph(self):
        return self._doc._handle.graph(self._revision)

    def metrics(self):
        return self._doc._handle.metrics(self._revision)

    def fingerprints(self, fields=("l1", "l2")):
        """Select workload keys and inspection facts from this revision."""
        if self._revision != self._doc.revision:
            raise DocumentError("StaleRevision")
        return self._doc._handle.fingerprints(self._revision, list(_items(fields)))

    def traverse(self, root, direction="above"):
        return self._doc._handle.traverse(self._revision, self._key(root), direction)
