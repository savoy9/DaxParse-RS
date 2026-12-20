use super::{Column, batch, options};
use arrow_array::{
    Array, ArrayRef, ListArray, StructArray,
    builder::{ArrayBuilder, BooleanBuilder, Int32Builder, Int64Builder, StringBuilder},
};
use arrow_buffer::{NullBuffer, NullBufferBuilder, OffsetBuffer};
use arrow_schema::Field;
use dax_core::{ParseArena, ParseOptions, ReferenceKind, Severity, Utf16Mapper, parse_into};
use pyo3::prelude::*;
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

fn offset(n: usize) -> Result<i32, String> {
    n.try_into()
        .map_err(|_| "Arrow offset overflow; use smaller batches".into())
}

fn append(builder: &mut StringBuilder, value: &str) -> Result<(), String> {
    offset(builder.values_slice().len() + value.len())?;
    builder.append_value(value);
    Ok(())
}

#[derive(IntoPyObject)]
struct Issue {
    code: &'static str,
    severity: &'static str,
    start: u32,
    length: u32,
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
    parse_into(source, opts, arena);
    if arena.diagnostics.is_empty() {
        return Ok((0, 0));
    }
    let mapper = Utf16Mapper::new(source);
    let (mut errors, mut warnings) = (0, 0);
    for d in arena.diagnostics() {
        let (start, length) = mapper
            .span_to_utf16(d.span)
            .expect("diagnostic on a scalar boundary");
        let severity = match d.severity {
            Severity::Error => {
                errors += 1;
                "Error"
            }
            Severity::Warning => {
                warnings += 1;
                "Warning"
            }
            Severity::Info => "Info",
            Severity::Hidden => "Hidden",
        };
        emit(Issue {
            code: d.code.as_str(),
            severity,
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
    let opts = options(&source_kind)?;
    batch(py, array, |a, rows| {
        let mut arena = ParseArena::default();
        let mut valid = BooleanBuilder::with_capacity(a.len());
        let mut errors = Int32Builder::with_capacity(a.len());
        let mut warnings = Int32Builder::with_capacity(a.len());
        let mut offsets = Vec::with_capacity(a.len() + 1);
        offsets.push(0);
        let mut codes = StringBuilder::new();
        let mut severities = StringBuilder::new();
        let mut starts = Int64Builder::new();
        let mut lengths = Int64Builder::new();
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
    })
}

#[derive(IntoPyObject)]
struct Reference<'a> {
    kind: &'static str,
    name: Cow<'a, str>,
    qualifier: Option<Cow<'a, str>>,
    start: u32,
    length: u32,
}

fn references<'a>(
    arena: &'a mut ParseArena,
    source: &'a str,
    opts: ParseOptions,
) -> impl Iterator<Item = Reference<'a>> {
    parse_into(source, opts, arena);
    let mapper = Utf16Mapper::new(source);
    let arena = &*arena;
    arena.references(source).map(move |r| {
        let kind = match r.kind {
            ReferenceKind::Table => "Table",
            ReferenceKind::Column => "Column",
            ReferenceKind::Measure => "Measure",
            ReferenceKind::Function => "Function",
            ReferenceKind::Variable => "Variable",
            ReferenceKind::Parameter => "Parameter",
        };
        let (start, length) = mapper
            .span_to_utf16(arena.trimmed_span(r.node))
            .expect("reference on a scalar boundary");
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
    let values = references(&mut arena, &source, options(&source_kind)?).collect::<Vec<_>>();
    pyo3::types::PyList::new(py, values)
}

#[pyfunction]
pub(super) fn extract_references_arrow(
    py: Python<'_>,
    array: Column,
    source_kind: String,
) -> PyResult<Column> {
    let opts = options(&source_kind)?;
    batch(py, array, |a, rows| {
        let mut arena = ParseArena::default();
        let mut offsets = Vec::with_capacity(a.len() + 1);
        offsets.push(0);
        let mut kinds = StringBuilder::new();
        let mut nulls = NullBufferBuilder::new(a.len());
        let mut names = StringBuilder::new();
        let mut qualifiers = StringBuilder::new();
        let mut starts = Int64Builder::new();
        let mut lengths = Int64Builder::new();
        for row in rows {
            nulls.append(row.is_some());
            if let Some(source) = row {
                for r in references(&mut arena, source, opts) {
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
    })
}
