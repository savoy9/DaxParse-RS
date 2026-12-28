use super::{Column, Operation, batch, options};
use arrow_array::{
    Array, ArrayRef, ListArray, StructArray,
    builder::{ArrayBuilder, BooleanBuilder, Int32Builder, Int64Builder, StringBuilder},
};
use arrow_buffer::{NullBuffer, NullBufferBuilder, OffsetBuffer};
use arrow_data::ArrayData;
use arrow_schema::Field;
use dax_core::{
    DiagCode, LineIndex, ParseArena, ParseOptions, ReferenceKind, Severity, TextSpan, Utf16Mapper,
    parse_into, validate_into,
};
use pyo3::{exceptions::PyValueError, prelude::*};
use std::{borrow::Cow, sync::Arc};
pub(super) mod analysis;
mod fingerprint;

fn structure(columns: Vec<(&str, ArrayRef)>, nulls: Option<NullBuffer>) -> StructArray {
    structure_with(columns, nulls, |field| field)
}

fn structure_with(
    columns: Vec<(&str, ArrayRef)>,
    nulls: Option<NullBuffer>,
    describe: impl Fn(Field) -> Field,
) -> StructArray {
    let (fields, arrays): (Vec<_>, Vec<_>) = columns
        .into_iter()
        .map(|(name, array)| {
            (
                describe(Field::new(name, array.data_type().clone(), true)),
                array,
            )
        })
        .unzip();
    StructArray::new(fields.into(), arrays, nulls)
}

fn lists(values: StructArray, offsets: Vec<i32>, nulls: Option<NullBuffer>) -> ListArray {
    ListArray::new(
        Arc::new(Field::new_list_field(values.data_type().clone(), true)),
        OffsetBuffer::new(offsets.into()),
        Arc::new(values),
        nulls,
    )
}

pub(super) fn offset(n: usize) -> Result<i32, String> {
    n.try_into()
        .map_err(|_| "Arrow offset overflow; use smaller batches".into())
}

fn append(builder: &mut StringBuilder, value: &str) -> Result<(), String> {
    offset(builder.values_slice().len() + value.len())?;
    builder.append_value(value);
    Ok(())
}

fn utf16_spans(source: &str) -> impl Fn(TextSpan) -> (u32, u32) {
    let mapper = (!source.is_ascii()).then(|| Utf16Mapper::new(source));
    move |span| match &mapper {
        None => (span.start, span.length),
        Some(mapper) => mapper
            .span_to_utf16(span)
            .expect("span on a scalar boundary"),
    }
}

#[derive(IntoPyObject)]
pub(super) struct DiagnosticDefault {
    code: &'static str,
    severity: &'static str,
    message: &'static str,
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "Error",
        Severity::Warning => "Warning",
        Severity::Info => "Info",
        Severity::Hidden => "Hidden",
    }
}

#[pyfunction]
pub(super) fn diagnostic_catalog() -> Vec<DiagnosticDefault> {
    DiagCode::ALL
        .iter()
        .map(|code| DiagnosticDefault {
            code: code.as_str(),
            severity: severity_name(code.severity()),
            message: code.default_message(),
        })
        .collect()
}

#[derive(IntoPyObject)]
struct Highlight {
    start: u32,
    length: u32,
}

#[derive(IntoPyObject)]
struct Excerpt {
    start: u32,
    text: String,
    highlight: Highlight,
}

#[derive(IntoPyObject)]
pub(super) struct Location {
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
    excerpt: Option<Excerpt>,
}

#[pyfunction]
pub(super) fn diagnostic_locations(
    source: &str,
    spans: Vec<(u32, u32)>,
    include_excerpt: bool,
) -> PyResult<Vec<Location>> {
    super::check_source(source)?;
    if spans.is_empty() {
        return Ok(Vec::new());
    }
    let index = LineIndex::new(source);
    let mapper = index.mapper();
    spans
        .into_iter()
        .map(|(start, length)| {
            let loc = dax_diagnostics::locate(&index, start, length, include_excerpt)
                .map_err(PyValueError::new_err)?;
            let excerpt = loc.excerpt.map(|(left, right)| {
                let from = mapper.utf16_to_byte(left).unwrap() as usize;
                let to = mapper.utf16_to_byte(right).unwrap() as usize;
                Excerpt {
                    start: left,
                    text: source[from..to].to_owned(),
                    highlight: Highlight {
                        start: start - left,
                        length: length.min(right - start),
                    },
                }
            });
            Ok(Location {
                line: loc.line,
                column: loc.column,
                end_line: loc.end_line,
                end_column: loc.end_column,
                excerpt,
            })
        })
        .collect()
}

#[derive(IntoPyObject)]
pub(super) struct Issue {
    code: &'static str,
    severity: &'static str,
    start: u32,
    length: u32,
}

#[pyclass(module = "dax_parse._native")]
pub(super) struct Document(
    dax_core::Document,
    std::sync::OnceLock<Option<LineIndex<'static>>>,
    std::sync::OnceLock<Box<dax_analysis::bindings::Cache>>,
);

use super::views::{self, node, node_key, token, token_key};

#[pyclass]
struct Cursor(views::Cursor);
type SpanPair = (u32, u32);
type Proposal = (u32, u32, String, Option<SpanPair>);

#[derive(IntoPyObject)]
struct Edge {
    owner: u32,
    target: u32,
    sites: Vec<u32>,
}

#[derive(IntoPyObject)]
struct Graph {
    edges: Vec<Edge>,
    cycles: Vec<u32>,
    reachable: Vec<u32>,
    max_chain: Option<u32>,
}

impl From<dax_analysis::Graph> for Graph {
    fn from(g: dax_analysis::Graph) -> Self {
        Self {
            edges: g
                .edges
                .into_iter()
                .map(|e| Edge {
                    owner: e.owner,
                    target: e.target,
                    sites: e.sites,
                })
                .collect(),
            cycles: g.cycles,
            reachable: g.reachable,
            max_chain: g.max_chain,
        }
    }
}

#[derive(IntoPyObject)]
struct Declaration<'a> {
    id: u32,
    kind: String,
    name: &'a str,
    qualifier: Option<&'a str>,
    start: u32,
    length: u32,
    shadowed: Option<u32>,
}

#[derive(IntoPyObject)]
struct Occurrence<'a> {
    owner: u32,
    target: Option<u32>,
    ambiguous: bool,
    kind: &'static str,
    name: &'a str,
    qualifier: Option<&'a str>,
    start: u32,
    length: u32,
    argument: Option<u32>,
}

pyo3::import_exception!(dax_parse, DocumentError);

impl Document {
    fn index(&self, revision: u64) -> PyResult<&dax_analysis::bindings::Cache> {
        self.check_revision(revision)?;
        Ok(self.2.get_or_init(Default::default))
    }

    fn check_revision(&self, revision: u64) -> PyResult<()> {
        if self.0.revision() != revision {
            return Err(DocumentError::new_err("StaleRevision"));
        }
        Ok(())
    }

    fn mapper(&self) -> Option<&Utf16Mapper<'_>> {
        self.1
            .get_or_init(|| {
                (!self.source().is_ascii()).then(|| LineIndex::from_string(self.source().into()))
            })
            .as_ref()
            .map(LineIndex::mapper)
    }
    fn span(&self, span: TextSpan) -> (u32, u32) {
        self.mapper().map_or((span.start, span.length), |m| {
            m.span_to_utf16(span).unwrap()
        })
    }
    fn byte(&self, pos: u32) -> PyResult<u32> {
        match self.mapper() {
            Some(m) => m.utf16_to_byte(pos),
            None => (pos as usize <= self.source().len()).then_some(pos),
        }
        .ok_or_else(|| PyValueError::new_err("invalid UTF-16 offset"))
    }
    fn byte_span(&self, offset: u32, length: u32) -> PyResult<TextSpan> {
        let start = self.byte(offset)?;
        let end = self.byte(
            offset
                .checked_add(length)
                .ok_or_else(|| PyValueError::new_err("InvalidRange"))?,
        )?;
        Ok(TextSpan {
            start,
            length: end - start,
        })
    }
    fn checked_node(&self, revision: u64, id: u32) -> PyResult<dax_core::NodeId> {
        self.check_revision(revision)?;
        if id == 0 || id as usize > self.0.arena().nodes.len() {
            return Err(PyValueError::new_err("invalid node"));
        }
        Ok(node(id))
    }
}

#[pymethods]
impl Document {
    #[new]
    fn new(source: String, kind: &str, equals: bool, depth: i32) -> PyResult<Self> {
        let opts = ParseOptions {
            allow_leading_equals: equals,
            max_depth: depth,
            ..options(kind)?
        };
        dax_core::Document::parse(source, opts)
            .map(|d| Self(d, Default::default(), Default::default()))
            .map_err(|e| pyo3::exceptions::PyOverflowError::new_err(e.to_string()))
    }

    #[getter]
    fn source(&self) -> &str {
        self.0.source()
    }
    #[getter]
    fn source_kind(&self) -> String {
        format!("{:?}", self.0.options().source_kind)
    }
    #[getter]
    fn revision(&self) -> u64 {
        self.0.revision()
    }
    #[getter]
    fn is_valid(&self) -> bool {
        self.0.is_valid()
    }
    #[getter]
    fn diagnostics(&self) -> Vec<Issue> {
        self.0
            .diagnostics()
            .iter()
            .map(|d| {
                let (start, length) = self.span(d.span);
                Issue {
                    code: d.code.as_str(),
                    severity: severity_name(d.severity),
                    start,
                    length,
                }
            })
            .collect()
    }

    fn snapshot(&self) -> Self {
        Self(self.0.snapshot(), Default::default(), Default::default())
    }
    fn caret(&self, revision: u64, pos: u32, calls: bool) -> PyResult<Vec<u32>> {
        self.check_revision(revision)?;
        let byte = self.byte(pos)?;
        Ok(if calls {
            dax_editor::bindings::arguments(self.0.arena(), byte, |s| self.span(s))
        } else {
            dax_editor::bindings::adjacent(self.0.arena(), byte)
        })
    }
    fn expectations(&self, revision: u64, pos: u32) -> PyResult<Vec<String>> {
        self.check_revision(revision)?;
        Ok(dax_editor::bindings::expectations(
            self.0.arena(),
            self.source(),
            self.0.options(),
            self.byte(pos)?,
        ))
    }
    fn explain(&self, index: usize, group: bool) -> PyResult<Vec<String>> {
        dax_editor::bindings::evidence(
            self.0.arena(),
            self.source(),
            self.0.options(),
            index,
            group,
            |s| self.span(s),
        )
        .map_err(|e| PyValueError::new_err(e.to_string()))
    }
    fn correction(&self, revision: u64, index: usize) -> PyResult<Vec<String>> {
        self.check_revision(revision)?;
        let decision = dax_editor::bindings::correction(
            self.0.arena(),
            self.source(),
            self.0.options(),
            index,
        )
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(dax_editor::bindings::pack(decision, |s| self.span(s)))
    }
    fn rename(&self, revision: u64, pos: u32, name: &str) -> PyResult<Vec<String>> {
        let decision = dax_editor::bindings::rename(
            self.index(revision)?,
            self.0.arena(),
            self.source(),
            self.0.options(),
            self.byte(pos)?,
            name,
        )
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(dax_editor::bindings::pack(decision, |s| self.span(s)))
    }
    fn navigation(&self, revision: u64, pos: u32, question: u32) -> PyResult<Vec<u32>> {
        Ok(dax_editor::bindings::navigation(
            self.index(revision)?,
            self.0.arena(),
            self.source(),
            self.byte(pos)?,
            question,
            |s| self.span(s),
        ))
    }
    fn update(&mut self, source: String) -> PyResult<()> {
        self.0
            .update(source)
            .map_err(|e| pyo3::exceptions::PyOverflowError::new_err(e.to_string()))?;
        self.1.take();
        self.2.take();
        Ok(())
    }

    fn analysis_status(&self) -> (&'static str, u64, Option<Vec<Issue>>) {
        match dax_analysis::bindings::check(self.0.arena()) {
            Ok(()) => ("Valid", self.revision(), None),
            Err(dax_analysis::InputError::Empty) => ("Empty", self.revision(), None),
            Err(_) => ("Invalid", self.revision(), Some(self.diagnostics())),
        }
    }
    fn release_analysis(&mut self, revision: u64) -> PyResult<()> {
        self.check_revision(revision)?;
        self.2.take();
        Ok(())
    }
    fn fingerprints<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
        fields: Vec<String>,
    ) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
        fingerprint::scalar(py, self, revision, &fields)
    }
    fn metrics(&self, revision: u64) -> PyResult<std::collections::BTreeMap<&'static str, u32>> {
        let m = self.index(revision)?.metrics(self.0.arena());
        Ok(metric_fields(m).into_iter().collect())
    }
    fn declarations(&self, revision: u64) -> PyResult<Vec<Declaration<'_>>> {
        Ok(self
            .index(revision)?
            .declarations(self.0.arena(), self.source())
            .iter()
            .map(|d| {
                let (start, length) = self.span(d.span);
                Declaration {
                    id: d.id,
                    kind: format!("{:?}", d.kind),
                    name: &d.name,
                    qualifier: d.qualifier.as_deref(),
                    start,
                    length,
                    shadowed: d.shadowed,
                }
            })
            .collect())
    }
    fn occurrences(&self, revision: u64) -> PyResult<Vec<Occurrence<'_>>> {
        Ok(self
            .index(revision)?
            .occurrences(self.0.arena(), self.source())
            .iter()
            .map(|u| {
                let (start, length) = self.span(u.span);
                Occurrence {
                    owner: u.owner,
                    target: u.target,
                    ambiguous: u.ambiguous,
                    kind: reference_kind(u.kind),
                    name: &u.name,
                    qualifier: u.qualifier.as_deref(),
                    start,
                    length,
                    argument: u.argument,
                }
            })
            .collect())
    }
    fn visible(&self, revision: u64, id: u32) -> PyResult<Vec<u32>> {
        let at = self.checked_node(revision, id)?;
        Ok(self
            .index(revision)?
            .visible(self.0.arena(), self.source(), at))
    }
    fn graph(&self, revision: u64) -> PyResult<Graph> {
        Ok(self
            .index(revision)?
            .graph(self.0.arena(), self.source())
            .clone()
            .into())
    }
    fn traverse(&self, revision: u64, id: u32, direction: &str) -> PyResult<Graph> {
        let at = self.checked_node(revision, id)?;
        let direction = dax_analysis::bindings::direction(direction)
            .ok_or_else(|| PyValueError::new_err("invalid direction"))?;
        Ok(self
            .index(revision)?
            .traverse(self.0.arena(), self.source(), at, direction)
            .into())
    }
    fn outputs(&self, revision: u64) -> PyResult<Vec<(u32, u32, u32)>> {
        self.check_revision(revision)?;
        Ok(self
            .2
            .get_or_init(Default::default)
            .outputs(self.0.arena())
            .iter()
            .map(|o| {
                let (start, length) = self.span(o.span);
                (o.id, start, length)
            })
            .collect())
    }

    fn root(&self) -> (u64, u32) {
        (self.revision(), node_key(self.0.arena().root().unwrap()))
    }
    fn token_at(&self, pos: u32) -> PyResult<(u64, u32)> {
        let a = self.0.arena();
        let id = a
            .find_token(a.root().unwrap(), self.byte(pos)?, true)
            .unwrap();
        Ok((self.revision(), token_key(id)))
    }
    fn cursor(
        &self,
        revision: u64,
        id: u32,
        mode: u32,
        kind: u32,
        name: Option<String>,
    ) -> PyResult<Cursor> {
        Ok(Cursor(views::Cursor::new(
            self.0.arena(),
            self.checked_node(revision, id)?,
            mode,
            kind,
            name,
        )))
    }
    fn advance(&self, revision: u64, mut cursor: PyRefMut<'_, Cursor>) -> PyResult<u32> {
        self.check_revision(revision)?;
        Ok(cursor.0.advance(self.0.arena(), self.source()))
    }
    fn reference(&self, cursor: &Cursor) -> (u32, u32) {
        (cursor.0.reference, cursor.0.declaration)
    }
    fn child(&self, revision: u64, id: u32, index: i32) -> PyResult<u32> {
        Ok(views::child(
            self.0.arena(),
            self.checked_node(revision, id)?,
            index,
        ))
    }
    fn splice(
        &self,
        revision: u64,
        id: u32,
        start: usize,
        count: usize,
        texts: Vec<String>,
    ) -> PyResult<(SpanPair, String, SpanPair)> {
        let parts: Vec<_> = texts.iter().map(String::as_str).collect();
        let (range, replacement, guard) = dax_core::syntax::bindings::splice_list(
            self.0.arena(),
            self.source(),
            self.0.options(),
            self.checked_node(revision, id)?,
            start,
            count,
            &parts,
        )
        .map_err(|e| PyValueError::new_err(format!("{e:?}")))?;
        Ok((self.span(range), replacement, self.span(guard)))
    }
    fn apply(&mut self, revision: u64, edits: Vec<Proposal>) -> PyResult<()> {
        self.check_revision(revision)?;
        let mut batch = Vec::with_capacity(edits.len());
        for (offset, length, replacement, guard) in edits {
            let span = self.byte_span(offset, length)?;
            batch.push(match guard {
                Some((left, width)) => dax_core::syntax::bindings::guarded_edit(
                    span,
                    replacement,
                    self.byte_span(left, width)?,
                ),
                None => dax_core::Edit::raw(span, replacement),
            });
        }
        self.0
            .apply_edits(&batch)
            .map_err(|e| PyValueError::new_err(format!("{e:?}")))?;
        if self.revision() != revision {
            self.1.take();
            self.2.take();
        }
        Ok(())
    }
    fn references(&self) -> Vec<Reference<'_>> {
        let arena = self.0.arena();
        arena
            .references(self.source())
            .map(|r| {
                let (start, length) = self.span(arena.trimmed_span(r.node));
                Reference {
                    kind: reference_kind(r.kind),
                    name: r.name,
                    qualifier: r.qualifier,
                    start,
                    length,
                }
            })
            .collect()
    }
    fn node_span(&self, revision: u64, id: u32) -> PyResult<SpanPair> {
        Ok(self.span(
            self.0
                .arena()
                .trimmed_span(self.checked_node(revision, id)?),
        ))
    }
    fn node_info(&self, revision: u64, id: u32) -> PyResult<Vec<u32>> {
        let id = self.checked_node(revision, id)?;
        let a = self.0.arena();
        let n = a.nodes[id.index()];
        let (fs, fl) = self.span(n.full_span);
        Ok(vec![
            n.kind as u32,
            dax_core::syntax::bindings::argument_state(a, id).map_or(0, |s| s as u32),
            fs,
            fl,
            n.parent.map_or(0, node_key),
            n.contains_diagnostics as u32,
            n.contains_recovery as u32,
            a.trivia_owner(id).map_or(0, token_key),
            a.children(id).len() as u32,
        ])
    }
    fn token_info(&self, revision: u64, id: u32) -> PyResult<(String, Vec<u32>, String)> {
        self.check_revision(revision)?;
        let a = self.0.arena();
        if id == 0 || id as usize > a.tokens.len() {
            return Err(PyValueError::new_err("invalid token"));
        }
        let id = token(id);
        let t = a.tokens[id.index()];
        let (s, l) = self.span(t.span);
        Ok((
            format!("{:?}", t.kind),
            vec![
                s,
                l,
                a.token_parent(id).map_or(0, node_key),
                (t.state == dax_core::TokenState::Missing) as u32,
                t.leading_start,
                t.trailing_start,
                t.trailing_start + a.trivia(id).1.len() as u32,
            ],
            t.value_text(self.source()).into_owned(),
        ))
    }
    fn trivia_info(&self, revision: u64, i: u32) -> PyResult<(String, u32, u32, u32)> {
        self.check_revision(revision)?;
        let a = self.0.arena();
        let t = a
            .trivia
            .get(i as usize)
            .ok_or_else(|| PyValueError::new_err("invalid trivia"))?;
        let (s, l) = self.span(t.span);
        Ok((
            format!("{:?}", t.kind),
            s,
            l,
            a.structure(i).map_or(0, node_key),
        ))
    }
    fn spelling(&self, revision: u64, start: u32, length: u32) -> PyResult<&str> {
        self.check_revision(revision)?;
        Ok(self.byte_span(start, length)?.text(self.source()))
    }
    fn decoded_name(&self, revision: u64, id: u32) -> PyResult<Option<String>> {
        Ok(self
            .0
            .arena()
            .decoded_name(self.checked_node(revision, id)?, self.source())
            .map(Cow::into_owned))
    }
}

#[derive(IntoPyObject)]
pub(super) struct Summary {
    valid: bool,
    error_count: i32,
    warning_count: i32,
    diagnostics: Vec<Issue>,
}

fn check(
    arena: &mut ParseArena,
    source: &str,
    opts: ParseOptions,
    mut emit: impl FnMut(Issue) -> Result<(), String>,
) -> Result<(i32, i32), String> {
    validate_into(source, opts, arena);
    if arena.diagnostics.is_empty() {
        return Ok((0, 0));
    }
    let utf16 = utf16_spans(source);
    let (mut errors, mut warnings) = (0, 0);
    for d in arena.diagnostics() {
        let (start, length) = utf16(d.span);
        errors += i32::from(d.severity == Severity::Error);
        warnings += i32::from(d.severity == Severity::Warning);
        emit(Issue {
            code: d.code.as_str(),
            severity: severity_name(d.severity),
            start,
            length,
        })?;
    }
    Ok((errors, warnings))
}

#[pyfunction]
pub(super) fn validate(source: String, source_kind: String) -> PyResult<Summary> {
    super::check_source(&source)?;
    let mut diagnostics = Vec::new();
    let (error_count, warning_count) = check(
        &mut ParseArena::default(),
        &source,
        options(&source_kind)?,
        |issue| {
            diagnostics.push(issue);
            Ok(())
        },
    )
    .map_err(pyo3::exceptions::PyValueError::new_err)?;
    Ok(Summary {
        valid: error_count == 0,
        error_count,
        warning_count,
        diagnostics,
    })
}

#[pyfunction]
pub(super) fn validate_arrow(
    py: Python<'_>,
    array: Column,
    source_kind: String,
) -> PyResult<Column> {
    batch(py, array, Operation::Validate(options(&source_kind)?))
}

pub(super) fn validate_rows<'a>(
    rows: impl ExactSizeIterator<Item = Option<&'a str>>,
    opts: ParseOptions,
) -> Result<ArrayData, String> {
    let mut arena = ParseArena::default();
    let mut valid = BooleanBuilder::with_capacity(rows.len());
    let mut errors = Int32Builder::with_capacity(rows.len());
    let mut warnings = Int32Builder::with_capacity(rows.len());
    let mut offsets = Vec::with_capacity(rows.len() + 1);
    offsets.push(0);
    let issues = rows.len() / 16;
    let mut codes = StringBuilder::with_capacity(issues, issues * 8);
    let mut severities = StringBuilder::with_capacity(issues, issues * 7);
    let mut starts = Int64Builder::with_capacity(issues);
    let mut lengths = Int64Builder::with_capacity(issues);
    for row in rows {
        if let Some(source) = row {
            let (e, w) = check(&mut arena, source, opts, |issue| {
                append(&mut codes, issue.code)?;
                append(&mut severities, issue.severity)?;
                starts.append_value(i64::from(issue.start));
                lengths.append_value(i64::from(issue.length));
                Ok(())
            })?;
            valid.append_value(e == 0);
            errors.append_value(e);
            warnings.append_value(w);
        } else {
            valid.append_null();
            errors.append_null();
            warnings.append_null();
        }
        offsets.push(offset(codes.len())?);
    }
    let issues = structure(
        vec![
            ("code", Arc::new(codes.finish())),
            ("severity", Arc::new(severities.finish())),
            ("start", Arc::new(starts.finish())),
            ("length", Arc::new(lengths.finish())),
        ],
        None,
    );
    // An imported null buffer would keep every source buffer alive via FFI.
    let valid = valid.finish();
    let nulls = valid.nulls().cloned();
    Ok(structure(
        vec![
            ("valid", Arc::new(valid)),
            ("error_count", Arc::new(errors.finish())),
            ("warning_count", Arc::new(warnings.finish())),
            (
                "diagnostics",
                Arc::new(lists(issues, offsets, nulls.clone())),
            ),
        ],
        nulls,
    )
    .into_data())
}

#[derive(IntoPyObject)]
pub(super) struct Reference<'a> {
    kind: &'static str,
    name: Cow<'a, str>,
    qualifier: Option<Cow<'a, str>>,
    start: u32,
    length: u32,
}

fn reference_kind(kind: ReferenceKind) -> &'static str {
    match kind {
        ReferenceKind::Table => "Table",
        ReferenceKind::Column => "Column",
        ReferenceKind::Measure => "Measure",
        ReferenceKind::Function => "Function",
        ReferenceKind::Variable => "Variable",
        ReferenceKind::Parameter => "Parameter",
    }
}

fn metric_fields(m: dax_analysis::Metrics) -> [(&'static str, u32); 9] {
    [
        ("calls", m.calls),
        ("max_call_depth", m.max_call_depth),
        ("max_expression_depth", m.max_expression_depth),
        ("argument_slots", m.argument_slots),
        ("supplied", m.supplied),
        ("omitted", m.omitted),
        ("references", m.references),
        ("variables", m.variables),
        ("max_scope_depth", m.max_scope_depth),
    ]
}

fn references<'a, 'src: 'a>(
    arena: &'a mut ParseArena,
    source: &'src str,
    opts: ParseOptions,
    scratch: &'a mut Vec<dax_core::Reference<'src>>,
) -> impl ExactSizeIterator<Item = Reference<'src>> + 'a {
    let root = parse_into(source, opts, arena);
    arena.references_into(root, source, scratch);
    let utf16 = utf16_spans(source);
    let arena = &*arena;
    scratch.drain(..).map(move |r| {
        let kind = reference_kind(r.kind);
        let (start, length) = utf16(arena.trimmed_span(r.node));
        Reference {
            kind,
            name: r.name,
            qualifier: r.qualifier,
            start,
            length,
        }
    })
}

#[pyfunction]
pub(super) fn extract_references<'py>(
    py: Python<'py>,
    source: String,
    source_kind: String,
) -> PyResult<Bound<'py, pyo3::types::PyList>> {
    super::check_source(&source)?;
    let mut arena = ParseArena::default();
    let mut scratch = Vec::new();
    let values = references(&mut arena, &source, options(&source_kind)?, &mut scratch);
    pyo3::types::PyList::new(py, values)
}

#[pyfunction]
pub(super) fn extract_references_arrow(
    py: Python<'_>,
    array: Column,
    source_kind: String,
) -> PyResult<Column> {
    batch(py, array, Operation::References(options(&source_kind)?))
}

pub(super) fn reference_rows<'a>(
    rows: impl ExactSizeIterator<Item = Option<&'a str>>,
    opts: ParseOptions,
    bytes: usize,
) -> Result<ArrayData, String> {
    let mut arena = ParseArena::default();
    let mut offsets = Vec::with_capacity(rows.len() + 1);
    offsets.push(0);
    // Estimate one reference per dozen bytes, bounded for long literals.
    let refs = (bytes / 12).min(rows.len() * 4);
    let mut scratch = Vec::new();
    let mut kinds = StringBuilder::with_capacity(refs, refs * 8);
    let mut nulls = NullBufferBuilder::new(rows.len());
    let mut names = StringBuilder::with_capacity(refs, refs * 6);
    let mut qualifiers = StringBuilder::with_capacity(refs, refs * 2);
    let mut starts = Int64Builder::with_capacity(refs);
    let mut lengths = Int64Builder::with_capacity(refs);
    for row in rows {
        nulls.append(row.is_some());
        if let Some(source) = row {
            for r in references(&mut arena, source, opts, &mut scratch) {
                append(&mut kinds, r.kind)?;
                append(&mut names, &r.name)?;
                if let Some(q) = r.qualifier {
                    append(&mut qualifiers, &q)?;
                } else {
                    qualifiers.append_null();
                }
                starts.append_value(i64::from(r.start));
                lengths.append_value(i64::from(r.length));
            }
        }
        offsets.push(offset(kinds.len())?);
    }
    let values = structure(
        vec![
            ("kind", Arc::new(kinds.finish())),
            ("name", Arc::new(names.finish())),
            ("qualifier", Arc::new(qualifiers.finish())),
            ("start", Arc::new(starts.finish())),
            ("length", Arc::new(lengths.finish())),
        ],
        None,
    );
    Ok(lists(values, offsets, nulls.finish()).into_data())
}
