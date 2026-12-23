"""Live caret questions and detached UTF-16 results."""
from __future__ import annotations

from typing import Generic, NamedTuple, Optional, TypeVar
from .syntax import DocumentError, Span, Token, _token

T = TypeVar("T")
_confidence = ("Complete", "Partial", "Unavailable")
_slots = (None, "Present", "Omitted", "Missing", "Recovered")


class Fact(Generic[T]):
    def __init__(self, confidence: str, value: T):
        self.confidence, self.value = confidence, value


class ActiveCall(NamedTuple):
    callee: Span
    position: int
    slot: Optional[str]


class Expected(NamedTuple):
    role: str
    spelling: Optional[str]


class Expectations(NamedTuple):
    can_terminate: bool
    items: list[Expected]


class Definition(NamedTuple):
    kind: str
    span: Optional[Span]


def _expected(w):
    return Fact(w[0], Expectations(w[1] == "true", [
        Expected(w[i], w[i+1] or None) for i in range(2, len(w), 2)
    ]))


class Explanation(NamedTuple):
    observed: Span
    related: Optional[Span]
    hint: str
    expected: Fact[Expectations]
    grouped: list[int]

    @classmethod
    def _read(cls, w):
        s, n, other, width, count = map(int, w[1:6])
        return cls(Span(s, n), Span(other, width) if width else None, w[0],
                   _expected(w[6+count:]), list(map(int, w[6:6+count])))


class Cursor:
    def __init__(self, doc, offset: int):
        self._doc, self._revision, self._offset = doc, doc.revision, offset
        self._neighbors = doc._handle.caret(self._revision, offset, False)

    def _check(self):
        if self._revision != self._doc.revision:
            raise DocumentError("StaleRevision")
        return self._doc._handle

    def neighbors(self) -> tuple[Optional[Token], Optional[Token]]:
        self._check()
        left, right = self._neighbors
        return (_token(self._doc, self._revision, left) if left else None,
                _token(self._doc, self._revision, right) if right else None)

    def calls(self) -> Fact[list[ActiveCall]]:
        w = self._check().caret(self._revision, self._offset, True)
        return Fact(_confidence[w[0]], [
            ActiveCall(Span(w[i], w[i+1]), w[i+2], _slots[w[i+3]])
            for i in range(1, len(w), 4)
        ])

    def expectations(self) -> Fact[Expectations]:
        w = self._check().expectations(self._revision, self._offset)
        return _expected(w)

    def _spans(self, question: int) -> Fact[list[Span]]:
        w = self._check().navigation(self._revision, self._offset, question)
        return Fact(_confidence[w[0]], [Span(w[i], w[i+1]) for i in range(1, len(w), 2)])

    def visible(self) -> Fact[list[Span]]:
        return self._spans(0)

    def definition(self) -> Fact[Definition]:
        w = self._check().navigation(self._revision, self._offset, 1)
        kind = ("Local", "External", "Ambiguous", "Unknown")[w[1]]
        return Fact(_confidence[w[0]], Definition(kind, Span(*w[2:]) if w[1] == 0 else None))

    def references(self) -> Fact[list[Span]]:
        return self._spans(2)
