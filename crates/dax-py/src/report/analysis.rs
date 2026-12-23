//! Append only requested facts to Arrow buffers. One arena per worker,
//! one strict revision per non-null row; no per-row language objects.
use super::*;
use arrow_array::builder::ListBuilder;
use dax_analysis::{
    InputError,
    bindings::{Cache, check},
};

#[pyfunction]
pub(crate) fn analyze_arrow(
    py: Python<'_>,
    array: Column,
    source_kind: String,
    fields: Vec<String>,
) -> PyResult<Column> {
    if fields.is_empty() {
        return Err(PyValueError::new_err("select at least one analysis field"));
    }
    for (i, name) in fields.iter().enumerate() {
        if fields[..i].contains(name) {
            return Err(PyValueError::new_err(format!(
                "duplicate analysis field: {name}"
            )));
        }
        if !matches!(
            name.as_str(),
            "outputs"
                | "declarations"
                | "occurrences"
                | "edges"
                | "cycles"
                | "reachable"
                | "max_chain"
        ) && !metric_fields(Default::default())
            .iter()
            .any(|(field, _)| field == name)
        {
            return Err(PyValueError::new_err(format!(
                "unknown analysis field: {name}"
            )));
        }
    }
    batch(
        py,
        array,
        Operation::Analysis(options(&source_kind)?, &fields),
    )
}

#[derive(Default)]
struct Ranges {
    starts: Int64Builder,
    lengths: Int64Builder,
}

type Fields = Vec<(&'static str, ArrayRef)>;

impl Ranges {
    fn push(&mut self, (start, length): (u32, u32)) {
        self.starts.append_value(start.into());
        self.lengths.append_value(length.into());
    }
    fn finish(mut self, fields: &mut Fields) {
        fields.push(("start", Arc::new(self.starts.finish())));
        fields.push(("length", Arc::new(self.lengths.finish())));
    }
}

#[derive(Default)]
struct Records {
    offsets: Vec<i32>,
    ranges: Ranges,
    kinds: StringBuilder,
    names: StringBuilder,
    qualifiers: StringBuilder,
    ids: Int64Builder,
    links: Int64Builder,
    ambiguous: BooleanBuilder,
    arguments: Int64Builder,
    sites: ListBuilder<Int64Builder>,
}

impl Records {
    fn name(&mut self, kind: &str, name: &str, qualifier: Option<&str>) -> Result<(), String> {
        append(&mut self.kinds, kind)?;
        append(&mut self.names, name)?;
        if let Some(q) = qualifier {
            append(&mut self.qualifiers, q)?;
        } else {
            self.qualifiers.append_null();
        }
        Ok(())
    }
    fn end_row(&mut self) -> Result<(), String> {
        self.offsets.push(offset(self.ids.len())?);
        Ok(())
    }
    fn finish(mut self, name: &str, nulls: Option<NullBuffer>) -> ArrayRef {
        let mut fields: Fields = Vec::new();
        match name {
            "outputs" => fields.push(("id", Arc::new(self.ids.finish()))),
            "declarations" | "occurrences" => {
                if name == "declarations" {
                    fields.push(("id", Arc::new(self.ids.finish())));
                    fields.push(("shadowed", Arc::new(self.links.finish())));
                } else {
                    fields.push(("owner", Arc::new(self.ids.finish())));
                    fields.push(("target", Arc::new(self.links.finish())));
                    fields.push(("ambiguous", Arc::new(self.ambiguous.finish())));
                    fields.push(("argument", Arc::new(self.arguments.finish())));
                }
                fields.push(("kind", Arc::new(self.kinds.finish())));
                fields.push(("name", Arc::new(self.names.finish())));
                fields.push(("qualifier", Arc::new(self.qualifiers.finish())));
            }
            "edges" => {
                fields.push(("owner", Arc::new(self.ids.finish())));
                fields.push(("target", Arc::new(self.links.finish())));
                fields.push(("sites", Arc::new(self.sites.finish())));
            }
            _ => unreachable!(),
        }
        if name != "edges" {
            self.ranges.finish(&mut fields);
        }
        Arc::new(lists(structure(fields, None), self.offsets, nulls))
    }
}

fn append_ids(
    builder: &mut ListBuilder<Int64Builder>,
    ids: &[u32],
    valid: bool,
) -> Result<(), String> {
    offset(builder.values().len() + ids.len())?;
    for &id in ids {
        builder.values().append_value(id.into());
    }
    builder.append(valid);
    Ok(())
}

enum Selected {
    Metric(usize, Int64Builder),
    Chain(Int64Builder),
    Ids(ListBuilder<Int64Builder>),
    Facts(Box<Records>),
}

impl Selected {
    fn new(name: &str) -> Self {
        match name {
            "cycles" | "reachable" => Self::Ids(Default::default()),
            "max_chain" => Self::Chain(Default::default()),
            "outputs" | "declarations" | "occurrences" | "edges" => {
                Self::Facts(Box::new(Records {
                    offsets: vec![0],
                    ..Default::default()
                }))
            }
            _ => Self::Metric(
                metric_fields(Default::default())
                    .iter()
                    .position(|(key, _)| *key == name)
                    .unwrap(),
                Default::default(),
            ),
        }
    }

    fn finish(self, name: &str, nulls: Option<NullBuffer>) -> ArrayRef {
        match self {
            Self::Metric(_, mut b) | Self::Chain(mut b) => Arc::new(b.finish()),
            Self::Ids(mut b) => Arc::new(b.finish()),
            Self::Facts(r) => r.finish(name, nulls),
        }
    }
}

pub(crate) fn rows<'a>(
    rows: impl ExactSizeIterator<Item = Option<&'a str>>,
    opts: ParseOptions,
    fields: &[String],
) -> Result<ArrayData, String> {
    let mut arena = ParseArena::default();
    let mut status = StringBuilder::with_capacity(rows.len(), rows.len() * 6);
    let mut valid = NullBufferBuilder::new(rows.len());
    let mut codes = StringBuilder::new();
    let mut severity = StringBuilder::new();
    let mut diagnostics = Ranges::default();
    let mut offsets = vec![0];
    let mut builders: Vec<_> = fields.iter().map(|name| Selected::new(name)).collect();
    for row in rows {
        let state = if let Some(source) = row {
            parse_into(source, opts, &mut arena);
            match check(&arena) {
                Ok(()) => "valid",
                Err(InputError::Empty) => "empty",
                Err(InputError::Invalid(_)) => "invalid",
            }
        } else {
            "null"
        };
        append(&mut status, state)?;
        let ok = state == "valid";
        valid.append(ok);
        let source = row.unwrap_or_default();
        let mapper = std::cell::OnceCell::new();
        let span = |s| mapper.get_or_init(|| utf16_spans(source))(s);
        if ok || state == "invalid" {
            for d in arena.diagnostics() {
                append(&mut codes, d.code.as_str())?;
                append(&mut severity, severity_name(d.severity))?;
                diagnostics.push(span(d.span));
            }
        }
        offsets.push(offset(codes.len())?);
        let cache = Cache::default();
        for (name, builder) in fields.iter().zip(&mut builders) {
            match builder {
                Selected::Metric(i, b) => b.append_option(
                    ok.then(|| i64::from(metric_fields(cache.metrics(&arena))[*i].1)),
                ),
                Selected::Chain(b) => b.append_option(
                    ok.then(|| cache.graph(&arena, source).max_chain)
                        .flatten()
                        .map(i64::from),
                ),
                Selected::Ids(b) => {
                    let ids = if ok {
                        let graph = cache.graph(&arena, source);
                        if name == "cycles" {
                            graph.cycles.as_slice()
                        } else {
                            &graph.reachable
                        }
                    } else {
                        &[]
                    };
                    append_ids(b, ids, ok)?;
                }
                Selected::Facts(b) => {
                    if ok {
                        match name.as_str() {
                            "outputs" => {
                                for o in cache.outputs(&arena) {
                                    b.ids.append_value(o.id.into());
                                    b.ranges.push(span(o.span));
                                }
                            }
                            "declarations" => {
                                for d in cache.declarations(&arena, source) {
                                    b.ids.append_value(d.id.into());
                                    b.links.append_option(d.shadowed.map(i64::from));
                                    b.name(
                                        &format!("{:?}", d.kind),
                                        &d.name,
                                        d.qualifier.as_deref(),
                                    )?;
                                    b.ranges.push(span(d.span));
                                }
                            }
                            "occurrences" => {
                                for u in cache.occurrences(&arena, source) {
                                    b.ids.append_value(u.owner.into());
                                    b.links.append_option(u.target.map(i64::from));
                                    b.ambiguous.append_value(u.ambiguous);
                                    b.arguments.append_option(u.argument.map(i64::from));
                                    b.name(
                                        reference_kind(u.kind),
                                        &u.name,
                                        u.qualifier.as_deref(),
                                    )?;
                                    b.ranges.push(span(u.span));
                                }
                            }
                            "edges" => {
                                for e in &cache.graph(&arena, source).edges {
                                    b.ids.append_value(e.owner.into());
                                    b.links.append_value(e.target.into());
                                    append_ids(&mut b.sites, &e.sites, true)?;
                                }
                            }
                            _ => unreachable!(),
                        }
                    }
                    b.end_row()?;
                }
            }
        }
    }
    let mut issues: Fields = vec![
        ("code", Arc::new(codes.finish())),
        ("severity", Arc::new(severity.finish())),
    ];
    diagnostics.finish(&mut issues);
    let mut columns: Vec<(&str, ArrayRef)> = vec![
        ("status", Arc::new(status.finish())),
        (
            "diagnostics",
            Arc::new(lists(structure(issues, None), offsets, None)),
        ),
    ];
    let nulls = valid.finish();
    for (name, builder) in fields.iter().zip(builders) {
        columns.push((name, builder.finish(name, nulls.clone())));
    }
    Ok(structure(columns, None).into_data())
}
