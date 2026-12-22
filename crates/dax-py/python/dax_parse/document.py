"""Owning syntax documents. Offsets in records and edits are UTF-16 units."""
from typing import NamedTuple

from . import _native
from .syntax import _node, _token


def _error(code, message, cls=ValueError):
    error = cls(message)
    error.code = code
    return error


def _source(value):
    if not isinstance(value, str):
        raise _error("InvalidInput", "expected a string")
    return value


class _Options(NamedTuple):
    source_kind: str
    allow_leading_equals: bool
    max_depth: int


class Document:
    """A recovered parse. Strictness checks construction only, not later updates."""
    __slots__ = ("_handle", "_options")

    def __init__(self, source, *, source_kind="Expression", allow_leading_equals=False,
                 max_depth=256, strict=False):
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
        return _node(self, self._handle.root())

    def token_at(self, offset):
        if type(offset) is not int:
            raise _error("InvalidRange", "expected a UTF-16 offset")
        try:
            return _token(self, self._handle.token_at(offset))
        except (OverflowError, ValueError) as exc:
            raise _error("InvalidRange", "invalid UTF-16 offset") from exc

    def references(self):
        return self._handle.references()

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
