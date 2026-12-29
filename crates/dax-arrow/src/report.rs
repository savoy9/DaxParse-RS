use arrow_array::{
    Array, ArrayRef, ListArray, StructArray,
    builder::{ArrayBuilder, BooleanBuilder, Int32Builder, Int64Builder, StringBuilder},
};
use arrow_buffer::{NullBuffer, NullBufferBuilder, OffsetBuffer};
use arrow_data::ArrayData;
use arrow_schema::{DataType, Field};
use dax_core::{
    ParseArena, ParseOptions, ReferenceKind, Severity, TextSpan, Utf16Mapper, parse_into,
    validate_into,
};
use std::{borrow::Cow, sync::Arc};
pub(super) mod analysis;
pub(super) mod fingerprint;

pub fn check_type(dtype: &DataType) -> Result<(), &'static str> {
    match dtype {
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => Ok(()),
        _ => Err("expected an Arrow string, large_string or string_view array"),
    }
}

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

pub fn utf16_spans(source: &str) -> impl Fn(TextSpan) -> (u32, u32) {
    let mapper = (!source.is_ascii()).then(|| Utf16Mapper::new(source));
    move |span| match &mapper {
        None => (span.start, span.length),
        Some(mapper) => mapper
            .span_to_utf16(span)
            .expect("span on a scalar boundary"),
    }
}

pub fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "Error",
        Severity::Warning => "Warning",
        Severity::Info => "Info",
        Severity::Hidden => "Hidden",
    }
}

pub struct Issue {
    pub code: &'static str,
    pub severity: &'static str,
    pub start: u32,
    pub length: u32,
}

pub fn check(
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

pub struct Reference<'a> {
    pub kind: &'static str,
    pub name: Cow<'a, str>,
    pub qualifier: Option<Cow<'a, str>>,
    pub start: u32,
    pub length: u32,
}

pub fn reference_kind(kind: ReferenceKind) -> &'static str {
    match kind {
        ReferenceKind::Table => "Table",
        ReferenceKind::Column => "Column",
        ReferenceKind::Measure => "Measure",
        ReferenceKind::Function => "Function",
        ReferenceKind::Variable => "Variable",
        ReferenceKind::Parameter => "Parameter",
    }
}

pub fn metric_fields(m: dax_analysis::Metrics) -> [(&'static str, u32); 9] {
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

pub fn references<'a, 'src: 'a>(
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
