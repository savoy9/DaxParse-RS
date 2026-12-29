use super::*;
use dax_analysis::bindings::{FINGERPRINT_VERSION, FingerprintFields};
use dax_arrow::bindings::{error_name, fact, select};
use pyo3::types::{PyBytes, PyDict};

#[derive(IntoPyObject)]
struct Fact<'a> {
    slot: Option<u32>,
    category: String,
    spelling: &'a str,
    value: &'a str,
    start: u32,
    length: u32,
    role: String,
    operator: Option<String>,
    side: Option<String>,
    call_start: Option<u32>,
    call_length: Option<u32>,
    argument: Option<u32>,
}

pub(super) fn scalar<'py>(
    py: Python<'py>,
    doc: &Document,
    revision: u64,
    fields: &[String],
) -> PyResult<Bound<'py, PyDict>> {
    let cache = doc.index(revision)?;
    let mut selected = FingerprintFields::default();
    if fields.is_empty() {
        return Err(PyValueError::new_err(
            "select at least one fingerprint field",
        ));
    }
    for (i, name) in fields.iter().enumerate() {
        if fields[..i].contains(name) || !select(&mut selected, name) {
            return Err(PyValueError::new_err(format!(
                "invalid or duplicate fingerprint field: {name}"
            )));
        }
    }
    let result = selected
        .read(
            cache,
            doc.0.arena(),
            doc.source(),
            doc.0.options().source_kind,
        )
        .map_err(|e| DocumentError::new_err(error_name(e)))?;
    let out = PyDict::new(py);
    out.set_item("version", FINGERPRINT_VERSION)?;
    out.set_item("source_kind", doc.source_kind())?;
    for (level, digest, key) in [
        ("l1", selected.l1, result.fingerprints.normalized),
        ("l2", selected.l2, result.fingerprints.parameterized),
    ] {
        if let Some(key) = key {
            if digest {
                out.set_item(level, PyBytes::new(py, &key.digest))?;
            }
            if let Some(bytes) = key.canonical {
                out.set_item(format!("{level}_canonical"), PyBytes::new(py, &bytes))?;
            }
        }
    }
    if let Some(rows) = result.inventory {
        out.set_item(
            "literals",
            rows.iter()
                .map(|l| {
                    let row = fact(l, |s| doc.span(s));
                    Fact {
                        slot: row.slot,
                        category: row.category,
                        spelling: row.spelling,
                        value: row.value,
                        start: row.start,
                        length: row.length,
                        role: row.role,
                        operator: row.operator,
                        side: row.side,
                        call_start: row.call_start,
                        call_length: row.call_length,
                        argument: row.argument,
                    }
                })
                .collect::<Vec<_>>(),
        )?;
    }
    if let Some(t) = result.template {
        let span = utf16_spans(&t.text);
        let placeholders: Vec<_> = t
            .placeholders
            .into_iter()
            .map(|s| {
                let (start, length) = span(s);
                Highlight { start, length }
            })
            .collect();
        out.set_item("template", &t.text)?;
        out.set_item("placeholders", placeholders)?;
    }
    Ok(out)
}
