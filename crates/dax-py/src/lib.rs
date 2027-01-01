use arrow_array::make_array;
use arrow_data::ArrayData;
use arrow_pyarrow::PyArrowType;
use dax_arrow::{Operation, Selection, bindings};
use dax_core::{ParseOptions, SourceKind};
use pyo3::{
    exceptions::{PyTypeError, PyValueError},
    prelude::*,
};

type Column = PyArrowType<ArrayData>;

mod report;
mod rewrite;
#[path = "../../binding_views.rs"]
mod views;

fn check_source(source: &str) -> PyResult<()> {
    if source.len() > u32::MAX as usize {
        return Err(PyValueError::new_err(
            "DAX source exceeds the 32-bit byte span limit",
        ));
    }
    Ok(())
}

fn options(kind: &str) -> PyResult<ParseOptions> {
    use SourceKind::*;
    let source_kind = match kind.to_ascii_lowercase().as_str() {
        "expression" => Expression,
        "measure" => Measure,
        "calculatedcolumn" => CalculatedColumn,
        "calculatedtable" => CalculatedTable,
        "calculationitem" => CalculationItem,
        "formatstringexpression" => FormatStringExpression,
        "rowlevelsecurity" => RowLevelSecurity,
        "detailrows" => DetailRows,
        "datacoverage" => DataCoverage,
        "udfbody" => UdfBody,
        "query" => Query,
        "visualcalculation" => VisualCalculation,
        "formuladefinition" => FormulaDefinition,
        _ => return Err(PyValueError::new_err("unknown DAX source_kind")),
    };
    Ok(ParseOptions {
        source_kind,
        ..Default::default()
    })
}

fn batch(py: Python<'_>, input: Column, operation: Operation<'_>) -> PyResult<Column> {
    bindings::check_type(input.0.data_type()).map_err(PyTypeError::new_err)?;
    let array = make_array(input.0);
    // Keep the imported owner alive until Python is reattached, including on error.
    py.detach(|| operation.run(array.as_ref()))
        .map(PyArrowType)
        .map_err(PyValueError::new_err)
}

#[pyfunction]
fn analyze_arrow(
    py: Python<'_>,
    array: Column,
    source_kind: String,
    fields: Vec<String>,
    catalog: Option<&report::Catalog>,
) -> PyResult<Column> {
    let mut selection = Selection::new(fields).map_err(PyValueError::new_err)?;
    if let Some(catalog) = catalog {
        selection = selection
            .with_catalog(catalog.0.clone())
            .map_err(PyValueError::new_err)?;
    }
    batch(
        py,
        array,
        Operation::Analysis(options(&source_kind)?, selection),
    )
}

#[pyfunction]
fn strip_comments_arrow(py: Python<'_>, array: Column) -> PyResult<Column> {
    batch(py, array, Operation::Strip)
}

#[pyfunction]
fn strip_comments(source: String) -> PyResult<String> {
    check_source(&source)?;
    bindings::strip(&source).map_err(PyValueError::new_err)
}

#[pymodule]
mod _native {
    #[pymodule_export]
    use super::report::{Catalog, Document};
    #[pymodule_export]
    use super::report::{
        diagnostic_catalog, diagnostic_locations, extract_references, extract_references_arrow,
        validate, validate_arrow,
    };
    #[pymodule_export]
    use super::rewrite::{
        apply_edits, apply_edits_in_span, quote_bracketed_name, quote_string_literal,
        quote_table_name, rename_references, rename_references_arrow,
    };
    #[pymodule_export]
    use super::{analyze_arrow, strip_comments, strip_comments_arrow};
}
