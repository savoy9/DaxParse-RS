//! Append only requested facts to Arrow buffers. One arena per worker,
//! one strict revision per non-null row; no per-row language objects.
use super::*;
use arrow_array::builder::{BinaryBuilder, FixedSizeBinaryBuilder, ListBuilder};
use dax_analysis::{
    InputError,
    bindings::{Cache, Catalog, DEPENDENCY_FIELDS, FingerprintFields, check},
};
mod mask;

/// Ordered, validated analysis fields. Derived columns cannot be selected directly.
pub struct Selection {
    fields: Vec<String>,
    fingerprints: Option<FingerprintFields>,
    masked_text: bool,
    catalog: Option<Arc<Catalog>>,
}

impl Selection {
    /// Reject empty, unknown or repeated names before processing any input.
    pub fn new(fields: impl IntoIterator<Item = impl Into<String>>) -> Result<Self, String> {
        let mut fields: Vec<String> = fields.into_iter().map(Into::into).collect();
        if fields.is_empty() {
            return Err("select at least one analysis field".into());
        }
        let mut selection = FingerprintFields::default();
        let mut masked_text = false;
        for (i, name) in fields.iter().enumerate() {
            if fields[..i].contains(name) {
                return Err(format!("duplicate analysis field: {name}"));
            }
            if name == "masked_text" {
                masked_text = true;
                continue;
            }
            if fingerprint::select(&mut selection, name) {
                continue;
            }
            if !DEPENDENCY_FIELDS.contains(&name.as_str())
                && !metric_fields(Default::default())
                    .iter()
                    .any(|(field, _)| field == name)
            {
                return Err(format!("unknown analysis field: {name}"));
            }
        }
        if selection.template {
            fields.push("placeholders".into());
        }
        let products = masked_text || selection != FingerprintFields::default();
        if products {
            fields.push("fingerprint_error".into());
        }
        Ok(Self {
            fields,
            fingerprints: products.then_some(selection),
            masked_text,
            catalog: None,
        })
    }

    #[doc(hidden)]
    #[cfg(feature = "_bindings")]
    pub fn with_catalog(mut self, catalog: Arc<Catalog>) -> Result<Self, String> {
        if !self.fields.iter().any(|name| name == "occurrences") {
            return Err("catalog requires the occurrences field".into());
        }
        self.catalog = Some(catalog);
        Ok(self)
    }
}

/// Internal adapter for ordered, possibly mixed-kind native batches. Like
/// `Operation::Analysis`, but references can share the same recoverable CST.
#[cfg(feature = "_bindings")]
pub struct BatchPlan {
    selection: Selection,
    validation: bool,
}

#[cfg(feature = "_bindings")]
impl BatchPlan {
    pub fn new(fields: Vec<String>, refs: bool, validation: bool) -> Result<Self, String> {
        let mut selection = if fields.is_empty() {
            Selection {
                fields,
                fingerprints: None,
                masked_text: false,
                catalog: None,
            }
        } else {
            Selection::new(fields)?
        };
        if refs {
            selection.fields.push("refs".into());
        }
        Ok(Self {
            selection,
            validation,
        })
    }

    pub fn run(
        &self,
        inputs: &[(Option<&str>, dax_core::SourceKind)],
        kind: Option<dax_core::SourceKind>,
    ) -> Result<StructArray, String> {
        let data = rows(
            inputs.iter().map(|r| r.0),
            ParseOptions {
                source_kind: kind.unwrap_or(dax_core::SourceKind::Expression),
                ..Default::default()
            },
            &self.selection,
            Some(BatchOptions {
                inputs,
                mixed: kind.is_none(),
                validation: self.validation,
            }),
            #[cfg(test)]
            None,
        )?;
        Ok(StructArray::from(data))
    }
}

pub(crate) struct BatchOptions<'a> {
    inputs: &'a [(Option<&'a str>, dax_core::SourceKind)],
    mixed: bool,
    validation: bool,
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
struct CatalogFields {
    status: StringBuilder,
    index: Int64Builder,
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
    catalog: Option<Box<CatalogFields>>,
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
            "declarations" | "occurrences" | "refs" => {
                if name == "declarations" {
                    fields.push(("id", Arc::new(self.ids.finish())));
                    fields.push(("shadowed", Arc::new(self.links.finish())));
                } else if name == "occurrences" {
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
        if let Some(mut catalog) = self.catalog {
            fields.push(("catalog_status", Arc::new(catalog.status.finish())));
            fields.push(("catalog_index", Arc::new(catalog.index.finish())));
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
    Digest(FixedSizeBinaryBuilder),
    Canonical(BinaryBuilder),
    Literals(Box<fingerprint::Literals>),
    Template(StringBuilder),
    MaskedText(StringBuilder),
    Placeholders(Vec<i32>, Ranges),
    Failure(StringBuilder),
    Metric(usize, Int64Builder),
    Chain(Int64Builder),
    Ids(ListBuilder<Int64Builder>),
    Facts(Box<Records>),
}

impl Selected {
    fn new(name: &str, rows: usize, catalog: bool) -> Self {
        match name {
            "l1" | "l2" => Self::Digest(FixedSizeBinaryBuilder::with_capacity(rows, 16)),
            "l1_canonical" | "l2_canonical" => Self::Canonical(Default::default()),
            "literals" => Self::Literals(Box::new(fingerprint::Literals::new())),
            "template" => Self::Template(Default::default()),
            "masked_text" => Self::MaskedText(Default::default()),
            "placeholders" => Self::Placeholders(vec![0], Ranges::default()),
            "fingerprint_error" => Self::Failure(StringBuilder::with_capacity(rows, 0)),
            "cycles" | "reachable" => Self::Ids(Default::default()),
            "max_chain" => Self::Chain(Int64Builder::with_capacity(rows)),
            "outputs" | "declarations" | "occurrences" | "edges" | "refs" => {
                Self::Facts(Box::new(Records {
                    offsets: vec![0],
                    catalog: (catalog && name == "occurrences").then(Default::default),
                    ..Default::default()
                }))
            }
            _ => Self::Metric(
                metric_fields(Default::default())
                    .iter()
                    .position(|(key, _)| *key == name)
                    .unwrap(),
                Int64Builder::with_capacity(rows),
            ),
        }
    }

    fn finish(
        self,
        name: &str,
        nulls: Option<NullBuffer>,
        product_nulls: Option<NullBuffer>,
    ) -> ArrayRef {
        match self {
            Self::Digest(mut b) => Arc::new(b.finish()),
            Self::Canonical(mut b) => Arc::new(b.finish()),
            Self::Literals(b) => b.finish(product_nulls),
            Self::Template(mut b) | Self::MaskedText(mut b) | Self::Failure(mut b) => {
                Arc::new(b.finish())
            }
            Self::Placeholders(offsets, ranges) => {
                let mut fields = Vec::new();
                ranges.finish(&mut fields);
                Arc::new(lists(structure(fields, None), offsets, product_nulls))
            }
            Self::Metric(_, mut b) | Self::Chain(mut b) => Arc::new(b.finish()),
            Self::Ids(mut b) => Arc::new(b.finish()),
            Self::Facts(r) => r.finish(name, nulls),
        }
    }
}

pub(crate) fn rows<'a>(
    rows: impl ExactSizeIterator<Item = Option<&'a str>>,
    opts: ParseOptions,
    plan: &Selection,
    batch: Option<BatchOptions<'_>>,
    #[cfg(test)] fail_at: Option<(usize, dax_analysis::FingerprintError)>,
) -> Result<ArrayData, String> {
    let fields = &plan.fields;
    let selection = plan.fingerprints;
    let mut masked = String::new();
    let mut arena = ParseArena::default();
    let mut status = StringBuilder::with_capacity(rows.len(), rows.len() * 6);
    let mut valid = NullBufferBuilder::new(rows.len());
    let mut product_valid = selection
        .filter(|f| f.literals || f.template)
        .map(|_| NullBufferBuilder::new(rows.len()));
    let mut codes = StringBuilder::new();
    let mut severity = StringBuilder::new();
    let mut diagnostics = Ranges::default();
    let mut offsets = Vec::with_capacity(rows.len() + 1);
    offsets.push(0);
    let mut builders: Vec<_> = fields
        .iter()
        .map(|name| Selected::new(name, rows.len(), plan.catalog.is_some()))
        .collect();
    let validation = batch.as_ref().is_some_and(|b| b.validation);
    let mut present = NullBufferBuilder::new(rows.len());
    let mut scratch = Vec::new();
    for (i, row) in rows.enumerate() {
        let mut opts = opts;
        if let Some(b) = &batch {
            opts.source_kind = b.inputs[i].1;
            present.append(row.is_some());
        }
        let mut failure = None;
        let state = if let Some(source) = row {
            parse_into(source, opts, &mut arena);
            match check(&arena) {
                Ok(()) => "valid",
                Err(InputError::Empty) => "empty",
                Err(e @ InputError::Invalid(_)) => {
                    if selection.is_some() && e.is_limit_exceeded() {
                        failure = Some("LimitExceeded");
                    }
                    "invalid"
                }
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
        if ok || state == "invalid" || (validation && row.is_some()) {
            for d in arena.diagnostics() {
                append(&mut codes, d.code.as_str())?;
                append(&mut severity, severity_name(d.severity))?;
                diagnostics.push(span(d.span));
            }
        }
        offsets.push(offset(codes.len())?);
        let cache = Cache::default();
        let products = if let Some(selected) = selection
            && ok
        {
            let result = if plan.masked_text {
                mask::read(
                    selected,
                    &cache,
                    &arena,
                    source,
                    opts.source_kind,
                    &mut masked,
                )
            } else {
                selected.read(&cache, &arena, source, opts.source_kind)
            };
            #[cfg(test)]
            let result = match fail_at {
                Some((row, error)) if row == status.len() - 1 => Err(error),
                _ => result,
            };
            match result {
                Ok(out) => Some(out),
                Err(e) => {
                    failure = Some(fingerprint::error_name(e));
                    None
                }
            }
        } else {
            None
        };
        if let Some(valid) = &mut product_valid {
            valid.append(products.is_some());
        }
        let products = products.as_ref();
        for (name, builder) in fields.iter().zip(&mut builders) {
            match builder {
                Selected::Digest(b) => {
                    if let Some(out) = products {
                        let keys = &out.fingerprints;
                        let key = if name == "l1" {
                            &keys.normalized
                        } else {
                            &keys.parameterized
                        };
                        b.append_value(key.as_ref().unwrap().digest)
                            .map_err(|e| e.to_string())?;
                    } else {
                        b.append_null();
                    }
                }
                Selected::Canonical(b) => {
                    if let Some(out) = products {
                        let keys = &out.fingerprints;
                        let key = if name == "l1_canonical" {
                            &keys.normalized
                        } else {
                            &keys.parameterized
                        };
                        let bytes = key.as_ref().unwrap().canonical.as_ref().unwrap();
                        offset(b.values_slice().len() + bytes.len())?;
                        b.append_value(bytes);
                    } else {
                        b.append_null();
                    }
                }
                Selected::Literals(b) => b.push(
                    products
                        .and_then(|out| out.inventory.as_deref())
                        .unwrap_or_default(),
                    span,
                )?,
                Selected::Template(b) => {
                    if let Some(t) = products.and_then(|out| out.template.as_ref()) {
                        append(b, &t.text)?;
                    } else {
                        b.append_null();
                    }
                }
                Selected::MaskedText(b) => {
                    if products.is_some() {
                        append(b, &masked)?;
                    } else {
                        b.append_null();
                    }
                }
                Selected::Placeholders(offsets, ranges) => {
                    if let Some(t) = products.and_then(|out| out.template.as_ref()) {
                        let position = utf16_spans(&t.text);
                        for &s in &t.placeholders {
                            ranges.push(position(s));
                        }
                    }
                    offsets.push(offset(ranges.starts.len())?);
                }
                Selected::Failure(b) => {
                    if let Some(error) = failure {
                        append(b, error)?;
                    } else {
                        b.append_null();
                    }
                }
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
                    if name == "refs" {
                        if row.is_some() {
                            arena.references_into(arena.root().unwrap(), source, &mut scratch);
                            for r in scratch.drain(..) {
                                b.name(reference_kind(r.kind), &r.name, r.qualifier.as_deref())?;
                                b.ranges.push(span(arena.trimmed_span(r.node)));
                            }
                        }
                        b.offsets.push(offset(b.kinds.len())?);
                        continue;
                    }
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
                                let uses = cache.occurrences(&arena, source);
                                if let (Some(catalog), Some(fields)) =
                                    (&plan.catalog, &mut b.catalog)
                                {
                                    let row =
                                        catalog.for_row(&cache, &arena, source, opts.source_kind);
                                    for u in uses {
                                        let (status, index) = row.candidate(u);
                                        if let Some(status) = status {
                                            append(&mut fields.status, status)?;
                                        } else {
                                            fields.status.append_null();
                                        }
                                        fields.index.append_option(index);
                                    }
                                }
                                for u in uses {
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
    let present = present.finish();
    let mut columns: Vec<(&str, ArrayRef)> = vec![
        ("status", Arc::new(status.finish())),
        (
            "diagnostics",
            Arc::new(lists(
                structure(issues, None),
                offsets,
                if validation { present.clone() } else { None },
            )),
        ),
    ];
    let nulls = valid.finish();
    let product_nulls = product_valid.and_then(|mut b| b.finish());
    for (name, builder) in fields.iter().zip(builders) {
        columns.push((
            name,
            builder.finish(
                name,
                if name == "refs" {
                    present.clone()
                } else {
                    nulls.clone()
                },
                product_nulls.clone(),
            ),
        ));
    }
    Ok(structure_with(columns, None, |field| {
        let mut field = fingerprint::field(field, opts.source_kind);
        if batch.as_ref().is_some_and(|b| b.mixed) {
            field.metadata_mut().remove("dax.source_kind");
        }
        field
    })
    .into_data())
}

#[test]
fn fingerprint_failure_preserves_valid_arrow_row() {
    use arrow_array::{StringArray, cast::AsArray, types::Int64Type};
    use dax_analysis::FingerprintError::{LimitExceeded, UnsupportedSyntax};

    let products = [
        "l1",
        "l2",
        "l1_canonical",
        "l2_canonical",
        "literals",
        "template",
        "masked_text",
    ];
    let selection = Selection::new(products.into_iter().chain(["calls", "occurrences"])).unwrap();
    let batch = |failure| {
        let sources = ["(a) => a + 1", "(x: Mystery) => ABS(x + 2)", "(b) => b + 3"];
        let data = rows(
            sources.into_iter().map(Some),
            ParseOptions {
                source_kind: dax_core::SourceKind::UdfBody,
                ..Default::default()
            },
            &selection,
            None,
            failure,
        )
        .unwrap();
        data.validate_full().unwrap();
        StructArray::from(data)
    };
    let control = batch(None);
    let column = |name| control.column_by_name(name).unwrap();
    assert_eq!(column("status").as_string::<i32>().value(1), "valid");
    assert_eq!(column("fingerprint_error").null_count(), 3);
    assert_eq!(column("calls").as_primitive::<Int64Type>().value(1), 1);
    assert_eq!(column("diagnostics").as_list::<i32>().value_length(1), 1);
    assert!(column("occurrences").as_list::<i32>().value_length(1) > 0);

    for (error, code) in [
        (UnsupportedSyntax, "UnsupportedSyntax"),
        (LimitExceeded, "LimitExceeded"),
    ] {
        let actual = batch(Some((1, error)));
        for name in ["status", "diagnostics", "calls", "occurrences"] {
            assert_eq!(actual.column_by_name(name).unwrap(), column(name), "{name}");
        }
        for name in products.into_iter().chain(["placeholders"]) {
            assert_eq!(column(name).null_count(), 0, "{name}");
            assert!(actual.column_by_name(name).unwrap().is_null(1), "{name}");
        }
        assert_eq!(
            actual
                .column_by_name("fingerprint_error")
                .unwrap()
                .as_string::<i32>(),
            &StringArray::from(vec![None, Some(code), None])
        );
        for i in [0, 2] {
            assert_eq!(actual.slice(i, 1), control.slice(i, 1));
        }
    }
}
