"""Live, revision-bound views. Iterate with walk() or ancestors()."""
from __future__ import annotations

from typing import Generic, Iterator, NamedTuple, Optional, Sequence, Type, TypeVar, overload


class DocumentError(Exception):
    def __init__(self, code: str):
        super().__init__(code)
        self.code = code


class Span(NamedTuple):
    start: int
    length: int


class Edit:
    """Opaque original-revision proposal created only by syntax views."""
    __slots__ = ("__proposal",)

    def __init__(self):
        raise TypeError("create a proposal with replace_with or splice")

    @classmethod
    def _new(cls, owner, revision, edit, guard=None):
        result = object.__new__(cls)
        result.__proposal = (owner, revision, edit, guard)
        return result

    def _unpack(self, owner, revision):
        original, issued, edit, guard = self.__proposal
        if original is not owner:
            raise DocumentError("ForeignDocument")
        if issued != revision:
            raise DocumentError("StaleRevision")
        return edit, guard


class _View:
    __slots__ = ("_doc", "_revision", "_id", "_kind", "_span", "_data")

    def __init__(self, doc, revision, key, kind, span, data):
        self._doc, self._revision, self._id = doc, revision, key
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
        handle = self._check()
        if self._span is None:
            self._span = Span(*handle.node_span(self._revision, self._id))
        return self._span

    @property
    def text(self) -> str:
        return self._check().spelling(self._revision, *self.span)


class Trivia(_View):
    @property
    def structure(self) -> Optional[NodeView]:
        self._check()
        return _node(self._doc, self._revision, self._data)


class _Editable(_View):
    def replace_with(self, replacement: str) -> Edit:
        from .document import _source, _native_error
        handle = self._check()
        try:
            _source(replacement).encode("utf8")
        except UnicodeError as exc:
            raise _native_error(exc) from exc
        return Edit._new(handle, self._revision, (*self.span, replacement))


class Token(_Editable):
    @property
    def parent(self) -> NodeView:
        self._check()
        return _node(self._doc, self._revision, self._data[2])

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
            kind, s, length, structure = self._check().trivia_info(self._revision, i)
            yield Trivia(self._doc, self._revision, i, kind, Span(s, length), structure)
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


class NodeView(_Editable):
    def _node(self, i):
        key = self._check().child(self._revision, self._id, i)
        return _node(self._doc, self._revision, key)

    def _token(self, i):
        key = self._check().child(self._revision, self._id, i)
        return _token(self._doc, self._revision, key)

    @property
    def full_span(self) -> Span:
        self._check()
        return Span(*self._data[2:4])

    @property
    def parent(self) -> Optional[NodeView]:
        self._check()
        return _node(self._doc, self._revision, self._data[4])

    @property
    def contains_diagnostics(self) -> bool:
        self._check()
        return bool(self._data[5])

    @property
    def contains_recovery(self) -> bool:
        self._check()
        return bool(self._data[6])

    @property
    def owner_token(self) -> Optional[Token]:
        self._check()
        return _token(self._doc, self._revision, self._data[7])

    def _direct(self, kind):
        return self._iterate(2, kind=kind)

    def _iterate(self, mode, view=None, name=None, kind=None):
        native = self._check()
        if view is None:
            view = NodeView
        if not isinstance(view, type) or view not in _filters or (
                name is not None and (view not in _named or not isinstance(name, str))):
            from .document import _error
            raise _error("InvalidOptions", "invalid syntax filter")
        try:
            cursor = native.cursor(self._revision, self._id, mode, _filters[view] if kind is None else kind, name)
        except UnicodeError as exc:
            from .document import _native_error
            raise _native_error(exc) from exc

        def matches():
            while key := native.advance(self._revision, cursor):
                if view is ReferenceUse:
                    yield _node(self._doc, self._revision, key, native.reference(cursor))
                else:
                    yield (_token if mode == 3 else _node)(self._doc, self._revision, key)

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
        return self._check().decoded_name(self._revision, self._id)

    @property
    def qualifier(self) -> Optional[Name]:
        return self._node(0) if self.kind == "QualifiedName" else None

    @property
    def member(self) -> Name:
        return self._node(1) if self.kind == "QualifiedName" else self


class ReferenceUse(Name):
    @property
    def reference_kind(self) -> str:
        self._check()
        return ("Table", "Column", "Measure", "Function", "Variable", "Parameter")[self._ref[0]]

    @property
    def declaration(self) -> Optional[NodeView]:
        self._check()
        return _node(self._doc, self._revision, self._ref[1])


class Argument(NodeView):
    @property
    def expression(self) -> Optional[NodeView]:
        return None if self.kind == "OmittedArgument" else self._node(0)

    @property
    def state(self) -> str:
        self._check()
        return ("Present", "Omitted", "Missing", "Recovered")[self._data[1]]


class Separated(Generic[_T]):
    def __init__(self, node):
        self._list = node

    def __len__(self) -> int:
        self._list._check()
        return (self._list._data[8] - 1) // 2

    def __getitem__(self, index: int) -> _T:
        size = len(self)
        if index < 0:
            index += size
        if not 0 <= index < size:
            raise IndexError(index)
        return self._list._node(index * 2 + 1)

    def __iter__(self) -> Iterator[_T]:
        for i in range(len(self)):
            yield self[i]
        self._list._check()

    def splice(self, start: int, count: int, texts: Sequence[str]) -> Edit:
        from .document import _range, _source, _error, _native_error, _items
        _range(start, count)
        if start + count > len(self):
            raise _error("InvalidRange", "splice outside list")
        parts = [_source(t) for t in _items(texts)]
        handle = self._list._check()
        try:
            span, replacement, guard = handle.splice(self._list._revision, self._list._id, start, count, parts)
        except (ValueError, OverflowError) as exc:
            raise _native_error(exc) from exc
        return Edit._new(handle, self._list._revision, (*span, replacement), guard)


def _node(doc, revision, key, reference=None):
    if not key:
        return None
    data = doc._handle.node_info(revision, key)
    kind, cls = _kinds[data[0]]
    if reference is not None:
        cls = ReferenceUse
    result = cls(doc, revision, key, kind, None, data)
    if reference is not None:
        result._ref = reference
    return result


def _token(doc, revision, key):
    if not key:
        return None
    kind, data, value = doc._handle.token_info(revision, key)
    return Token(doc, revision, key, kind, Span(*data[:2]), [*data, value])


# BEGIN generated syntax
class ExpressionUnit(NodeView):
    @property
    def body(self) -> NodeView:
        return self._node(-2)


class VisualCalculation(NodeView):
    @property
    def body(self) -> NodeView:
        return self._node(-2)


class UdfBody(NodeView):
    @property
    def body(self) -> Lambda:
        return self._node(0)


class FormulaDefinition(NodeView):
    @property
    def target(self) -> Optional[Name]:
        return self._node(-4)

    @property
    def body(self) -> NodeView:
        return self._node(-2)


class Query(NodeView):
    @property
    def statements(self) -> Iterator[NodeView]:
        return self._direct(4)

    @property
    def define(self) -> Optional[Define]:
        return next(self._direct(3104), None)

    @property
    def shape(self) -> Optional[VisualShape]:
        return next(self._direct(3300), None)

    @property
    def evaluations(self) -> Iterator[Evaluate]:
        return self._direct(3100)


class Define(NodeView):
    @property
    def definitions(self) -> Iterator[NodeView]:
        return self.children


class Evaluate(NodeView):
    @property
    def table(self) -> NodeView:
        return self._node(1)

    @property
    def shape(self) -> Optional[VisualShape]:
        return next(self._direct(3300), None)

    @property
    def order_by(self) -> Optional[OrderBy]:
        return next(self._direct(3101), None)

    @property
    def start_at(self) -> Optional[StartAt]:
        return next(self._direct(3103), None)


class OrderBy(NodeView):
    @property
    def items(self) -> Iterator[OrderItem]:
        return self._direct(3102)


class OrderItem(NodeView):
    @property
    def expression(self) -> NodeView:
        return self._node(0)

    @property
    def direction(self) -> Optional[Token]:
        return self._token(1)


class StartAt(NodeView):
    @property
    def expressions(self) -> Iterator[NodeView]:
        return self.children


class VisualShape(NodeView):
    @property
    def axes(self) -> Iterator[Axis]:
        return self._direct(3301)

    @property
    def densify(self) -> Optional[Densify]:
        return next(self._direct(3304), None)


class Axis(NodeView):
    @property
    def axis(self) -> NodeView:
        return self._node(1)

    @property
    def groups(self) -> Iterator[Group]:
        return self._direct(3302)

    @property
    def totals(self) -> Iterator[Total]:
        return self._direct(3303)

    @property
    def order_by(self) -> Optional[OrderBy]:
        return next(self._direct(3101), None)


class Group(NodeView):
    @property
    def expressions(self) -> Iterator[NodeView]:
        return self.children


class Total(NodeView):
    @property
    def expressions(self) -> Iterator[NodeView]:
        return self.children


class Densify(NodeView):
    @property
    def expression(self) -> NodeView:
        return self._node(1)


class AxisPair(NodeView):
    @property
    def rows_first(self) -> bool:
        return self._token(0).text.upper() == "ROWS"


class SortDirection(NodeView):
    @property
    def descending(self) -> bool:
        return self._token(0).text.upper() == "DESC"

    @property
    def blanks_first(self) -> bool:
        return self._token(2).text.upper() == "FIRST"


class Variables(NodeView):
    @property
    def declarations(self) -> Iterator[Variable]:
        return self._direct(2401)

    @property
    def return_clause(self) -> Return:
        return self._node(-1)


class Variable(NodeView):
    @property
    def name(self) -> Token:
        return self._token(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)


class QueryVariable(NodeView):
    @property
    def name(self) -> Token:
        return self._token(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)


class Return(NodeView):
    @property
    def expression(self) -> NodeView:
        return self._node(1)


class Lambda(NodeView):
    @property
    def open(self) -> Token:
        return self._node(0)._token(0)

    @property
    def parameters(self) -> Separated[Parameter]:
        return Separated(self._node(0))

    @property
    def close(self) -> Token:
        return self._node(0)._token(-1)

    @property
    def body(self) -> NodeView:
        return self._node(2)


class Parameter(NodeView):
    @property
    def name(self) -> Token:
        return self._token(0)

    @property
    def hints(self) -> Iterator[NodeView]:
        return (v for n in self._direct(2603) for v in n.children)

    @property
    def default_value(self) -> Optional[NodeView]:
        return next((n._node(1) for n in self._direct(2607)), None)


class Measure(NodeView):
    @property
    def name(self) -> Name:
        return self._node(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)

    @property
    def annotations(self) -> Iterator[Annotation]:
        return self._direct(3207)


class Function(NodeView):
    @property
    def name(self) -> Name:
        return self._node(1)

    @property
    def body(self) -> Lambda:
        return self._node(3)

    @property
    def annotations(self) -> Iterator[Annotation]:
        return self._direct(3207)


class Annotation(NodeView):
    @property
    def name(self) -> Token:
        return self._token(0)

    @property
    def value(self) -> NodeView:
        return self._node(2)


class Call(NodeView):
    @property
    def callee(self) -> Name:
        return self._node(0)

    @property
    def open(self) -> Token:
        return self._node(1)._token(0)

    @property
    def arguments(self) -> Separated[Argument]:
        return Separated(self._node(1))

    @property
    def close(self) -> Token:
        return self._node(1)._token(-1)


class Literal(NodeView):
    @property
    def literal(self) -> Token:
        return self._token(0)


class Variation(NodeView):
    @property
    def base(self) -> Name:
        return self._node(0)

    @property
    def dot(self) -> Token:
        return self._token(1)

    @property
    def suffix(self) -> Name:
        return self._node(2)


class Unary(NodeView):
    @property
    def operator(self) -> Token:
        return self._token(0)

    @property
    def operand(self) -> NodeView:
        return self._node(1)


class Parentheses(NodeView):
    @property
    def open(self) -> Token:
        return self._token(0)

    @property
    def expression(self) -> NodeView:
        return self._node(1)

    @property
    def close(self) -> Token:
        return self._token(2)


class ColumnDefinition(NodeView):
    @property
    def name(self) -> Name:
        return self._node(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)

    @property
    def annotations(self) -> Iterator[Annotation]:
        return self._direct(3207)


class TableDefinition(NodeView):
    @property
    def name(self) -> Name:
        return self._node(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)

    @property
    def annotations(self) -> Iterator[Annotation]:
        return self._direct(3207)

    @property
    def shape(self) -> Optional[VisualShape]:
        return next(self._direct(3300), None)


class MParameterDefinition(NodeView):
    @property
    def name(self) -> Name:
        return self._node(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)

    @property
    def annotations(self) -> Iterator[Annotation]:
        return self._direct(3207)


class EntityDefinition(NodeView):
    @property
    def name(self) -> Name:
        return self._node(1)

    @property
    def initializer(self) -> NodeView:
        return self._node(3)

    @property
    def annotations(self) -> Iterator[Annotation]:
        return self._direct(3207)


class RowConstructor(NodeView):
    @property
    def open(self) -> Token:
        return self._token(0)

    @property
    def elements(self) -> Separated[NodeView]:
        return Separated(self)

    @property
    def close(self) -> Token:
        return self._token(-1)


class TableConstructor(NodeView):
    @property
    def open(self) -> Token:
        return self._token(0)

    @property
    def elements(self) -> Separated[NodeView]:
        return Separated(self)

    @property
    def close(self) -> Token:
        return self._token(-1)


class Binary(NodeView):
    @property
    def left(self) -> NodeView:
        return self._node(0)

    @property
    def operator(self) -> Token:
        return self._token(1)

    @property
    def right(self) -> NodeView:
        return self._node(2)


class Membership(NodeView):
    @property
    def left(self) -> NodeView:
        return self._node(0)

    @property
    def operator(self) -> Token:
        return self._token(1)

    @property
    def right(self) -> NodeView:
        return self._node(2)


_filters = {NodeView: 0, Name: 1, ReferenceUse: 2, Argument: 3,
            ExpressionUnit: 3000,
            VisualCalculation: 3003,
            UdfBody: 3001,
            FormulaDefinition: 3004,
            Query: 3002,
            Define: 3104,
            Evaluate: 3100,
            OrderBy: 3101,
            OrderItem: 3102,
            StartAt: 3103,
            VisualShape: 3300,
            Axis: 3301,
            Group: 3302,
            Total: 3303,
            Densify: 3304,
            AxisPair: 2303,
            SortDirection: 2304,
            Variables: 2400,
            Variable: 2401,
            QueryVariable: 3203,
            Return: 2402,
            Lambda: 2600,
            Parameter: 2602,
            Measure: 3200,
            Function: 3204,
            Annotation: 3207,
            Call: 2004,
            Literal: 2005,
            Variation: 2006,
            Unary: 2001,
            Parentheses: 2000,
            ColumnDefinition: 3201,
            TableDefinition: 3202,
            MParameterDefinition: 3205,
            EntityDefinition: 3206,
            RowConstructor: 2501,
            TableConstructor: 2500,
            Binary: 2002,
            Membership: 2003,
            }
_named = {Name, ReferenceUse, Call, Variable, QueryVariable, Parameter, Measure, Function, Annotation, ColumnDefinition, TableDefinition, MParameterDefinition, EntityDefinition}
_kinds = {
    2000: ("ParenthesizedExpression", Parentheses),
    2001: ("PrefixUnaryExpression", Unary),
    2002: ("BinaryExpression", Binary),
    2003: ("MembershipExpression", Membership),
    2004: ("CallExpression", Call),
    2005: ("LiteralExpression", Literal),
    2006: ("VariationExpression", Variation),
    2200: ("IdentifierName", Name),
    2201: ("QuotedName", Name),
    2202: ("BracketedName", Name),
    2203: ("QualifiedName", Name),
    2204: ("DottedName", Name),
    2300: ("ArgumentList", NodeView),
    2301: ("Argument", Argument),
    2302: ("OmittedArgument", Argument),
    2303: ("AxisPair", AxisPair),
    2304: ("SortDirection", SortDirection),
    2400: ("VariableExpression", Variables),
    2401: ("VariableDeclaration", Variable),
    2402: ("ReturnClause", Return),
    2500: ("TableConstructorExpression", TableConstructor),
    2501: ("RowConstructorExpression", RowConstructor),
    2600: ("LambdaExpression", Lambda),
    2601: ("ParameterList", NodeView),
    2602: ("Parameter", Parameter),
    2603: ("ParameterTypeClause", NodeView),
    2604: ("TypeHint", NodeView),
    2605: ("SubtypeHint", NodeView),
    2606: ("PassingModeHint", NodeView),
    2607: ("DefaultValueClause", NodeView),
    3000: ("ExpressionCompilationUnit", ExpressionUnit),
    3001: ("UdfBodyCompilationUnit", UdfBody),
    3002: ("QueryCompilationUnit", Query),
    3003: ("VisualCalculationCompilationUnit", VisualCalculation),
    3004: ("FormulaDefinitionCompilationUnit", FormulaDefinition),
    3100: ("EvaluateStatement", Evaluate),
    3101: ("OrderByClause", OrderBy),
    3102: ("OrderByItem", OrderItem),
    3103: ("StartAtClause", StartAt),
    3104: ("DefineSection", Define),
    3200: ("MeasureDefinition", Measure),
    3201: ("ColumnDefinition", ColumnDefinition),
    3202: ("TableDefinition", TableDefinition),
    3203: ("QueryVariableDefinition", QueryVariable),
    3204: ("FunctionDefinition", Function),
    3205: ("MParameterDefinition", MParameterDefinition),
    3206: ("EntityDefinition", EntityDefinition),
    3207: ("DefinitionAnnotation", Annotation),
    3300: ("VisualShapeClause", VisualShape),
    3301: ("VisualAxisClause", Axis),
    3302: ("VisualGroupClause", Group),
    3303: ("VisualTotalClause", Total),
    3304: ("VisualDensifyClause", Densify),
    4000: ("SkippedTokens", NodeView),
    4001: ("MissingExpression", NodeView),
    4002: ("UnknownStatement", NodeView),
}
# END generated syntax
