"""Live, revision-bound views. Iterate with walk() or ancestors()."""
from __future__ import annotations

from typing import TYPE_CHECKING, Iterator, NamedTuple, Optional, Type, TypeVar, overload

if TYPE_CHECKING:
    from .document import Document


class DocumentError(Exception):
    def __init__(self, code: str):
        super().__init__(code)
        self.code = code


class Span(NamedTuple):
    start: int
    length: int


class _View:
    __slots__ = ("_doc", "_revision", "_id", "_kind", "_span", "_data")

    def __init__(self, doc, key, kind, span, data):
        self._doc, self._revision, self._id = doc, doc.revision, key
        self._kind, self._span, self._data = kind, span, data

    def __eq__(self, other):
        if not isinstance(other, _View):
            return NotImplemented
        return (self._doc is other._doc and self._revision == other._revision
                and self._id == other._id and self._kind == other._kind)

    def __hash__(self):
        return hash((self._doc, self._revision, self._id, self._kind))

    def _check(self):
        if self._revision != self._doc.revision:
            raise DocumentError("StaleRevision")
        return self._doc._handle

    @property
    def kind(self) -> str:
        self._check()
        return self._kind

    @property
    def span(self) -> Span:
        self._check()
        return self._span

    @property
    def text(self) -> str:
        return self._check().spelling(*self._span)


class Trivia(_View):
    @property
    def structure(self) -> Optional[NodeView]:
        self._check()
        return _node(self._doc, self._data)


class Token(_View):
    @property
    def parent(self) -> NodeView:
        self._check()
        return _node(self._doc, self._data[2])

    @property
    def is_missing(self) -> bool:
        self._check()
        return bool(self._data[3])

    @property
    def value_text(self) -> str:
        self._check()
        return self._data[7]

    def _trivia(self, start, end):
        for i in range(start, end):
            kind, s, length, structure = self._check().trivia_info(i)
            yield Trivia(self._doc, i, kind, Span(s, length), structure)
        self._check()

    @property
    def leading_trivia(self) -> Iterator[Trivia]:
        self._check()
        return self._trivia(*self._data[4:6])

    @property
    def trailing_trivia(self) -> Iterator[Trivia]:
        self._check()
        return self._trivia(*self._data[5:7])


_T = TypeVar("_T", bound="NodeView")


class NodeView(_View):
    @property
    def full_span(self) -> Span:
        self._check()
        return Span(*self._data[3:5])

    @property
    def parent(self) -> Optional[NodeView]:
        self._check()
        return _node(self._doc, self._data[5])

    @property
    def contains_diagnostics(self) -> bool:
        self._check()
        return bool(self._data[6])

    @property
    def contains_recovery(self) -> bool:
        self._check()
        return bool(self._data[7])

    @property
    def owner_token(self) -> Optional[Token]:
        self._check()
        return _token(self._doc, self._data[8])

    def _iterate(self, mode, view=None, name=None):
        native = self._check()
        if view is None:
            view = NodeView
        if view not in _filters or (name is not None and (view not in _named or not isinstance(name, str))):
            from .document import _error
            raise _error("InvalidOptions", "invalid syntax filter")
        cursor = native.cursor(self._id, mode, _filters[view], name)

        def matches():
            while key := self._check().advance(cursor):
                yield (_token if mode == 3 else _node)(self._doc, key)

        return matches()

    @overload
    def walk(self) -> Iterator[NodeView]: ...
    @overload
    def walk(self, view: Type[_T], *, name: Optional[str] = ...) -> Iterator[_T]: ...
    def walk(self, view=None, *, name=None):
        return self._iterate(0, view, name)

    @overload
    def ancestors(self) -> Iterator[NodeView]: ...
    @overload
    def ancestors(self, view: Type[_T], *, name: Optional[str] = ...) -> Iterator[_T]: ...
    def ancestors(self, view=None, *, name=None):
        return self._iterate(1, view, name)

    @property
    def children(self) -> Iterator[NodeView]:
        return self._iterate(2)

    def tokens(self) -> Iterator[Token]:
        return self._iterate(3)


class Name(NodeView):
    @property
    def name(self) -> str:
        return self._check().decoded_name(self._id)


def _node(doc, key):
    if not key:
        return None
    data = doc._handle.node_info(key)
    kind, cls = _kinds[data[0]]
    return cls(doc, key, kind, Span(*data[1:3]), data)


def _token(doc, key):
    if not key:
        return None
    kind, data, value = doc._handle.token_info(key)
    return Token(doc, key, kind, Span(*data[:2]), [*data, value])


# BEGIN generated syntax
_filters = {NodeView: 0, Name: 1}
_named = {Name}
_kinds = {
    2000: ("ParenthesizedExpression", NodeView),
    2001: ("PrefixUnaryExpression", NodeView),
    2002: ("BinaryExpression", NodeView),
    2003: ("MembershipExpression", NodeView),
    2004: ("CallExpression", NodeView),
    2005: ("LiteralExpression", NodeView),
    2006: ("VariationExpression", NodeView),
    2200: ("IdentifierName", Name),
    2201: ("QuotedName", Name),
    2202: ("BracketedName", Name),
    2203: ("QualifiedName", Name),
    2204: ("DottedName", Name),
    2300: ("ArgumentList", NodeView),
    2301: ("Argument", NodeView),
    2302: ("OmittedArgument", NodeView),
    2400: ("VariableExpression", NodeView),
    2401: ("VariableDeclaration", NodeView),
    2402: ("ReturnClause", NodeView),
    2500: ("TableConstructorExpression", NodeView),
    2501: ("RowConstructorExpression", NodeView),
    2600: ("LambdaExpression", NodeView),
    2601: ("ParameterList", NodeView),
    2602: ("Parameter", NodeView),
    2603: ("ParameterTypeClause", NodeView),
    2604: ("TypeHint", NodeView),
    2605: ("SubtypeHint", NodeView),
    2606: ("PassingModeHint", NodeView),
    2607: ("DefaultValueClause", NodeView),
    3000: ("ExpressionCompilationUnit", NodeView),
    3001: ("UdfBodyCompilationUnit", NodeView),
    3002: ("QueryCompilationUnit", NodeView),
    3003: ("VisualCalculationCompilationUnit", NodeView),
    3004: ("FormulaDefinitionCompilationUnit", NodeView),
    3100: ("EvaluateStatement", NodeView),
    3101: ("OrderByClause", NodeView),
    3102: ("OrderByItem", NodeView),
    3103: ("StartAtClause", NodeView),
    3104: ("DefineSection", NodeView),
    3200: ("MeasureDefinition", NodeView),
    3201: ("ColumnDefinition", NodeView),
    3202: ("TableDefinition", NodeView),
    3203: ("QueryVariableDefinition", NodeView),
    3204: ("FunctionDefinition", NodeView),
    3205: ("MParameterDefinition", NodeView),
    3206: ("EntityDefinition", NodeView),
    3207: ("DefinitionAnnotation", NodeView),
    3300: ("VisualShapeClause", NodeView),
    3301: ("VisualAxisClause", NodeView),
    3302: ("VisualGroupClause", NodeView),
    3303: ("VisualTotalClause", NodeView),
    3304: ("VisualDensifyClause", NodeView),
    4000: ("SkippedTokens", NodeView),
    4001: ("MissingExpression", NodeView),
    4002: ("UnknownStatement", NodeView),
}
# END generated syntax
