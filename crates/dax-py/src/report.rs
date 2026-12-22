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

fn structure(columns: Vec<(&str, ArrayRef)>, nulls: Option<NullBuffer>) -> StructArray {
    let (fields, arrays): (Vec<_>, Vec<_>) = columns
        .into_iter()
        .map(|(name, array)| (Field::new(name, array.data_type().clone(), true), array))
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
pub(super) struct Document(pub(super) dax_core::Document);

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
            .map(Self)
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
        let utf16 = utf16_spans(self.source());
        self.0
            .diagnostics()
            .iter()
            .map(|d| {
                let (start, length) = utf16(d.span);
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
        Self(self.0.snapshot())
    }
    fn update(&mut self, source: String) -> PyResult<()> {
        self.0
            .update(source)
            .map_err(|e| pyo3::exceptions::PyOverflowError::new_err(e.to_string()))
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
struct Reference<'a> {
    kind: &'static str,
    name: Cow<'a, str>,
    qualifier: Option<Cow<'a, str>>,
    start: u32,
    length: u32,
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
        let kind = match r.kind {
            ReferenceKind::Table => "Table",
            ReferenceKind::Column => "Column",
            ReferenceKind::Measure => "Measure",
            ReferenceKind::Function => "Function",
            ReferenceKind::Variable => "Variable",
            ReferenceKind::Parameter => "Parameter",
        };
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
