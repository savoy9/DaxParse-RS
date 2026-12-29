use super::{Span, Unit, View};
use crate::selection::Selection;
use base64::{Engine, engine::general_purpose::STANDARD};
use dax_analysis::{
    Analysis, InputError, Literal, Template,
    bindings::{FINGERPRINT_VERSION, metric_fields},
};
use dax_core::Utf16Mapper;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{self, Write};

pub(super) type Fields = BTreeMap<&'static str, Value>;

pub(super) fn collect(
    plan: &Selection,
    view: &View<'_>,
    result: &Result<Analysis<'_>, InputError<'_>>,
) -> Fields {
    let mut fields = Fields::new();
    let analysis = result.as_ref().ok();
    if !plan.metrics.is_empty() {
        let metrics = metric_fields(analysis.map(Analysis::metrics).unwrap_or_default());
        for &i in &plan.metrics {
            let (name, value) = metrics[i];
            fields.insert(name, json!(analysis.map(|_| value)));
        }
    }
    for &name in &plan.dependencies {
        fields.insert(
            name,
            analysis.map_or(Value::Null, |a| dependency(a, view, name)),
        );
    }
    let Some(selected) = plan.fingerprints else {
        return fields;
    };
    fields.insert("fingerprintVersion", json!(FINGERPRINT_VERSION));
    let products = match result {
        Ok(a) => match selected.read_analysis(a) {
            Ok(products) => Some(products),
            Err(error) => {
                fields.insert("fingerprintError", json!(format!("{error:?}")));
                None
            }
        },
        Err(error) => {
            if error.is_limit_exceeded() {
                fields.insert("fingerprintError", json!("LimitExceeded"));
            }
            None
        }
    };
    let keys = products.as_ref().map(|p| &p.fingerprints);
    for (level, canonical_field, digest, canonical, key) in [
        (
            "l1",
            "l1_canonical",
            selected.l1,
            selected.l1_canonical,
            keys.and_then(|k| k.normalized.as_ref()),
        ),
        (
            "l2",
            "l2_canonical",
            selected.l2,
            selected.l2_canonical,
            keys.and_then(|k| k.parameterized.as_ref()),
        ),
    ] {
        if digest {
            fields.insert(
                level,
                key.map_or(Value::Null, |k| {
                    Value::String(format!("{:032x}", u128::from_be_bytes(k.digest)))
                }),
            );
        }
        if canonical {
            fields.insert(
                canonical_field,
                key.map_or(Value::Null, |k| {
                    Value::String(STANDARD.encode(k.canonical.as_ref().unwrap()))
                }),
            );
        }
    }
    if selected.literals {
        let inventory = products.as_ref().and_then(|p| p.inventory.as_ref());
        fields.insert(
            "literals",
            inventory.map_or(Value::Null, |rows| {
                Value::Array(rows.iter().map(|row| literal(view, row)).collect())
            }),
        );
    }
    if selected.template {
        let template = products.and_then(|p| p.template);
        fields.insert(
            "placeholders",
            template
                .as_ref()
                .map_or(Value::Null, |t| placeholders(t, view.unit)),
        );
        fields.insert(
            "template",
            template.map_or(Value::Null, |t| Value::String(t.text)),
        );
    }
    fields
}

fn dependency(a: &Analysis<'_>, view: &View<'_>, name: &str) -> Value {
    match name {
        "outputs" => Value::Array(
            a.outputs()
                .iter()
                .map(|o| {
                    json!({
                        "id": o.id, "span": view.span(o.span)
                    })
                })
                .collect(),
        ),
        "declarations" => Value::Array(
            a.declarations()
                .iter()
                .map(|d| {
                    json!({
                        "id": d.id, "kind": format!("{:?}", d.kind), "span": view.span(d.span),
                        "name": d.name, "qualifier": d.qualifier, "shadowed": d.shadowed
                    })
                })
                .collect(),
        ),
        "occurrences" => Value::Array(
            a.occurrences()
                .iter()
                .map(|o| {
                    json!({
                        "owner": o.owner, "target": o.target, "ambiguous": o.ambiguous,
                        "kind": format!("{:?}", o.kind), "span": view.span(o.span),
                        "name": o.name, "qualifier": o.qualifier, "argument": o.argument
                    })
                })
                .collect(),
        ),
        "edges" => Value::Array(
            a.graph()
                .edges
                .iter()
                .map(|e| {
                    json!({
                        "owner": e.owner, "target": e.target, "sites": e.sites
                    })
                })
                .collect(),
        ),
        "cycles" => json!(a.graph().cycles),
        "reachable" => json!(a.graph().reachable),
        "max_chain" => json!(a.graph().max_chain),
        _ => unreachable!("validated dependency selector"),
    }
}

fn literal(view: &View<'_>, row: &Literal<'_>) -> Value {
    json!({
        "slot": row.slot, "category": format!("{:?}", row.category),
        "spelling": row.spelling, "value": row.value, "span": view.span(row.span),
        "role": format!("{:?}", row.role),
        "operator": row.operator.map(|(op, _)| format!("{op:?}")),
        "side": row.operator.map(|(_, side)| format!("{side:?}")),
        "call": row.call.map(|(span, _)| view.span(span)),
        "argument": row.call.map(|(_, index)| index)
    })
}

fn placeholders(template: &Template, unit: Unit) -> Value {
    // These ranges belong to the rewritten text, not the input revision.
    let mapper =
        (unit == Unit::Utf16 && !template.placeholders.is_empty() && !template.text.is_ascii())
            .then(|| Utf16Mapper::new(&template.text));
    Value::Array(
        template
            .placeholders
            .iter()
            .map(|&s| {
                let (start, length) = match &mapper {
                    Some(m) => m.span_to_utf16(s).unwrap(),
                    None => (s.start, s.length),
                };
                json!(Span {
                    start,
                    end: start + length
                })
            })
            .collect(),
    )
}

pub(super) fn human(
    fields: Fields,
    name: &str,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> io::Result<()> {
    for (field, value) in fields {
        match value {
            Value::String(message) if field == "fingerprintError" => {
                writeln!(errors, "{name}: fingerprint unavailable: {message}")?;
            }
            Value::String(text) => writeln!(out, "{field}: {text}")?,
            Value::Array(rows) if !rows.is_empty() => {
                for (i, row) in rows.iter().enumerate() {
                    writeln!(out, "{field}[{i}]: {row}")?;
                }
            }
            _ => writeln!(out, "{field}: {value}")?,
        }
    }
    Ok(())
}
