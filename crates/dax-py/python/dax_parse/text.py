"""Coordinate conversions without parsing. All offsets are scalar boundaries."""
from .document import _error, _source


def _check(source: str, position: int) -> None:
    if type(position) is not int or position < 0:
        raise _error("InvalidRange", "expected a nonnegative integer")
    try:
        _source(source).encode("utf-8")
    except UnicodeError as exc:
        raise _error("InvalidInput", "unpaired surrogate") from exc


def to_index(source: str, utf16_offset: int) -> int:
    _check(source, utf16_offset)
    units = 0
    for index, scalar in enumerate(source):
        if units == utf16_offset:
            return index
        units += 1 + (ord(scalar) > 0xffff)
    if units == utf16_offset:
        return len(source)
    raise _error("InvalidRange", "invalid UTF-16 offset")


def to_utf16(source: str, index: int) -> int:
    _check(source, index)
    if index > len(source):
        raise _error("InvalidRange", "index beyond input")
    return len(source[:index].encode("utf-16-le")) // 2
