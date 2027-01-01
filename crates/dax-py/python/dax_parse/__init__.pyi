from typing import Iterable, Literal, NamedTuple, Optional, Protocol, Sequence, TypedDict, Union, overload

import pyarrow as pa
from .syntax import DocumentError as DocumentError, Edit, NodeView, Token
from .editor import Cursor, Explanation, Proposal, Refusal

class _Options(NamedTuple):
    source_kind: str
    allow_leading_equals: bool
    max_depth: int

class Document:
    @property
    def root(self) -> NodeView: ...
    def token_at(self, offset: int) -> Token: ...
    def cursor(self, offset: int) -> Cursor: ...
    def explain(self, index: int, *, group: bool = ...) -> Explanation: ...
    def correction(self, index: int) -> Union[Proposal, Refusal]: ...
    def references(self) -> list[_Reference]: ...
    def analysis(self) -> Optional[_Analysis]: ...
    def format(self, *, line_width: int = ..., compact_parentheses: bool = ...,
               leading_commas: bool = ..., known_functions: Iterable[str] = ...) -> str: ...
    def __init__(self, source: str, *, source_kind: str = ..., allow_leading_equals: bool = ...,
                 max_depth: int = ..., strict: bool = ...) -> None: ...
    @property
    def source(self) -> str: ...
    @property
    def revision(self) -> int: ...
    @property
    def options(self) -> _Options: ...
    @property
    def diagnostics(self) -> list[_Issue]: ...
    @property
    def is_valid(self) -> bool: ...
    def snapshot(self) -> Document: ...
    def update(self, source: str) -> None: ...
    def apply_edits(self, edits: Sequence[Union[Edit, tuple[int, int, str]]]) -> None: ...

class _Span(TypedDict):
    start: int
    length: int

class _Issue(_Span):
    code: str
    severity: Literal["Error", "Warning", "Info", "Hidden"]

class _DiagnosticDefault(TypedDict):
    code: str
    severity: Literal["Error", "Warning", "Info", "Hidden"]
    message: str

class _Excerpt(TypedDict):
    start: int
    text: str
    highlight: _Span

class _FormattedDiagnostic(_DiagnosticDefault, _Span):
    line: int
    column: int
    end_line: int
    end_column: int
    excerpt: Optional[_Excerpt]

class _Summary(TypedDict):
    valid: bool
    error_count: int
    warning_count: int
    diagnostics: list[_Issue]

class _Reference(TypedDict):
    kind: Literal["Table", "Column", "Measure", "Function", "Variable", "Parameter"]
    name: str
    qualifier: Optional[str]
    start: int
    length: int

class _Output(_Span):
    id: int

class _Declaration(_Output):
    kind: str
    name: str
    qualifier: Optional[str]
    shadowed: Optional[int]

class _Occurrence(_Reference):
    owner: int
    target: Optional[int]
    ambiguous: bool
    argument: Optional[int]

_Catalog = Sequence[tuple[str, str, Literal["Column", "Measure"]]]

class _CatalogOccurrence(_Occurrence):
    catalog_status: Optional[Literal["qualified_candidate", "bare_candidate", "conflict", "blocked", "no_candidate"]]
    catalog_index: Optional[int]

class _Edge(TypedDict):
    owner: int
    target: int
    sites: list[int]

class _Graph(TypedDict):
    edges: list[_Edge]
    cycles: list[int]
    reachable: list[int]
    max_chain: Optional[int]

class _Metrics(TypedDict):
    calls: int
    max_call_depth: int
    max_expression_depth: int
    argument_slots: int
    supplied: int
    omitted: int
    references: int
    variables: int
    max_scope_depth: int

class _LiteralFact(_Span):
    slot: Optional[int]
    category: str
    spelling: str
    value: str
    role: Literal["Value", "OutputName", "SortDirection", "Uncertain"]
    operator: Optional[str]
    side: Optional[Literal["Left", "Right", "Unary"]]
    call_start: Optional[int]
    call_length: Optional[int]
    argument: Optional[int]

class _FingerprintContext(TypedDict):
    version: int
    source_kind: str

class _Fingerprints(_FingerprintContext, total=False):
    l1: bytes
    l2: bytes
    l1_canonical: bytes
    l2_canonical: bytes
    literals: list[_LiteralFact]
    template: str
    placeholders: list[_Span]

class _Analysis:
    def fingerprints(self, fields: Sequence[Literal["l1", "l2", "l1_canonical", "l2_canonical", "literals", "template"]] = ...) -> _Fingerprints: ...
    def outputs(self) -> list[_Output]: ...
    def declarations(self) -> list[_Declaration]: ...
    @overload
    def occurrences(self, *, catalog: None = ..., home_table: None = ...) -> list[_Occurrence]: ...
    @overload
    def occurrences(self, *, catalog: _Catalog, home_table: Optional[str] = ...) -> list[_CatalogOccurrence]: ...
    def visible(self, at: NodeView) -> list[int]: ...
    def graph(self) -> _Graph: ...
    def traverse(self, root: NodeView, direction: Literal["parents", "children", "above", "below", "full"] = ...) -> _Graph: ...
    def metrics(self) -> _Metrics: ...
    def release(self) -> None: ...

class _Array(Protocol):
    def __arrow_c_array__(self, requested_schema: object = ...) -> object: ...

class _Stream(Protocol):
    def __arrow_c_stream__(self, requested_schema: object = ...) -> object: ...

def format(source: str, source_kind: str = ..., *, allow_leading_equals: bool = ...,
           max_depth: int = ..., line_width: int = ..., compact_parentheses: bool = ...,
           leading_commas: bool = ..., known_functions: Iterable[str] = ...) -> str: ...
def validate(source: str, source_kind: str = ...) -> _Summary: ...
def diagnostic_catalog() -> list[_DiagnosticDefault]: ...
def format_diagnostics(
    source: str, diagnostics: Sequence[_Issue], *, include_excerpt: bool = ...,
) -> list[_FormattedDiagnostic]: ...
def extract_references(source: str, source_kind: str = ...) -> list[_Reference]: ...
def strip_comments(source: str) -> str: ...
def apply_edits(source: str, edits: Sequence[tuple[int, int, str]]) -> str: ...
def apply_edits_in_span(source: str, span: tuple[int, int], edits: Sequence[tuple[int, int, str]],
                        ownership: Literal["Neither", "Start", "End", "Both"]) -> str: ...
def quote_table_name(value: str) -> str: ...
def quote_bracketed_name(value: str) -> str: ...
def quote_string_literal(value: str) -> str: ...
def rename_references(
    source: str, kind: str, old_name: str, new_name: str, source_kind: str = ...,
    *, qualifier: Optional[str] = ...,
) -> str: ...

@overload
def analyze_arrow(array: _Array, fields: Sequence[str], source_kind: str = ..., *,
                  catalog: Optional[_Catalog] = ..., home_table: Optional[str] = ...) -> pa.StructArray: ...
@overload
def analyze_arrow(array: _Stream, fields: Sequence[str], source_kind: str = ..., *,
                  catalog: Optional[_Catalog] = ..., home_table: Optional[str] = ...) -> pa.ChunkedArray: ...
@overload
def validate_arrow(array: _Array, source_kind: str = ...) -> pa.StructArray: ...
@overload
def validate_arrow(array: _Stream, source_kind: str = ...) -> pa.ChunkedArray: ...
@overload
def extract_references_arrow(array: _Array, source_kind: str = ...) -> pa.ListArray: ...
@overload
def extract_references_arrow(array: _Stream, source_kind: str = ...) -> pa.ChunkedArray: ...
@overload
def strip_comments_arrow(array: _Array) -> pa.Array: ...
@overload
def strip_comments_arrow(array: _Stream) -> pa.ChunkedArray: ...
@overload
def rename_references_arrow(
    array: _Array, kind: str, old_name: str, new_name: str, source_kind: str = ...,
    *, qualifier: Optional[str] = ...,
) -> pa.Array: ...
@overload
def rename_references_arrow(
    array: _Stream, kind: str, old_name: str, new_name: str, source_kind: str = ...,
    *, qualifier: Optional[str] = ...,
) -> pa.ChunkedArray: ...
