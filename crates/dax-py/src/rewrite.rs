use super::{Column, Operation, batch, options};
use dax_arrow::{
    Rename,
    bindings::{identifier, rename},
};
use dax_core::{TextEdit, TextSpan, Utf16Mapper};
use pyo3::{exceptions::PyValueError, prelude::*};
#[pyfunction]
pub(super) fn quote_table_name(value: String) -> PyResult<String> {
    identifier(&value).map_err(PyValueError::new_err)?;
    Ok(dax_core::quote_table_name(&value))
}

#[pyfunction]
pub(super) fn quote_bracketed_name(value: String) -> PyResult<String> {
    identifier(&value).map_err(PyValueError::new_err)?;
    Ok(dax_core::quote_bracketed_name(&value))
}

#[pyfunction]
pub(super) fn quote_string_literal(value: String) -> String {
    dax_core::quote_string_literal(&value)
}

/// Apply (start, length, replacement) edits in original UTF-16 coordinates.
#[pyfunction]
pub(super) fn apply_edits(source: String, edits: Vec<(i64, i64, String)>) -> PyResult<String> {
    render(source, edits, None)
}

#[pyfunction]
pub(super) fn apply_edits_in_span(
    source: String,
    span: (u32, u32),
    edits: Vec<(i64, i64, String)>,
    ownership: &str,
) -> PyResult<String> {
    use dax_core::BoundaryOwnership::*;
    let policy = match ownership {
        "Neither" => Neither,
        "Start" => Start,
        "End" => End,
        "Both" => Both,
        _ => return Err(PyValueError::new_err("InvalidOptions")),
    };
    render(source, edits, Some((span, policy)))
}

fn render(
    source: String,
    edits: Vec<(i64, i64, String)>,
    selection: Option<((u32, u32), dax_core::BoundaryOwnership)>,
) -> PyResult<String> {
    super::check_source(&source)?;
    let mapper = Utf16Mapper::new(&source);
    let invalid = || PyValueError::new_err("invalid UTF-16 edit range");
    let mut patches = Vec::with_capacity(edits.len());
    for (offset, length, replacement) in &edits {
        let offset = u32::try_from(*offset).map_err(|_| invalid())?;
        let length = u32::try_from(*length).map_err(|_| invalid())?;
        let start = mapper.utf16_to_byte(offset).ok_or_else(invalid)?;
        let end = offset
            .checked_add(length)
            .and_then(|u| mapper.utf16_to_byte(u))
            .ok_or_else(invalid)?;
        patches.push(TextEdit {
            span: TextSpan {
                start,
                length: end - start,
            },
            replacement,
        });
    }
    if let Some(((offset, length), policy)) = selection {
        let start = mapper.utf16_to_byte(offset).ok_or_else(invalid)?;
        let end = offset
            .checked_add(length)
            .and_then(|u| mapper.utf16_to_byte(u))
            .ok_or_else(invalid)?;
        return dax_core::apply_edits_in_span(
            &source,
            TextSpan {
                start,
                length: end - start,
            },
            &patches,
            policy,
        )
        .map_err(|e| {
            PyValueError::new_err(if e == dax_core::EditError::Overlap {
                "Conflict"
            } else {
                "InvalidRange"
            })
        });
    }
    dax_core::apply_edits(&source, &patches)
        .map_err(|e| PyValueError::new_err(format!("invalid edits: {e:?}")))
}

#[pyfunction]
pub(super) fn rename_references_arrow(
    py: Python<'_>,
    array: Column,
    kind: String,
    old: String,
    new: String,
    source_kind: String,
    qualifier: Option<String>,
) -> PyResult<Column> {
    let rule = Rename::new(&kind, old, &new, qualifier).map_err(PyValueError::new_err)?;
    batch(py, array, Operation::Rename(options(&source_kind)?, rule))
}

#[pyfunction]
pub(super) fn rename_references(
    source: String,
    kind: String,
    old: String,
    new: String,
    source_kind: String,
    qualifier: Option<String>,
) -> PyResult<String> {
    super::check_source(&source)?;
    let rule = Rename::new(&kind, old, &new, qualifier).map_err(PyValueError::new_err)?;
    rename(rule, options(&source_kind)?, source).map_err(PyValueError::new_err)
}
