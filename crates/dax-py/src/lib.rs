use arrow_array::{
    Array, OffsetSizeTrait, builder::GenericStringBuilder, cast::AsArray, make_array,
};
use arrow_data::ArrayData;
use arrow_pyarrow::PyArrowType;
use arrow_schema::DataType;
use dax_core::{ParseArena, ParseOptions, SourceKind, lex_into};
use pyo3::{
    exceptions::{PyTypeError, PyValueError},
    prelude::*,
};

type Rows<'a> = Box<dyn Iterator<Item = Option<&'a str>> + 'a>;
type Column = PyArrowType<ArrayData>;

mod report;
mod rewrite;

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

fn batch(
    py: Python<'_>,
    input: Column,
    work: impl FnOnce(&dyn Array, Rows<'_>) -> Result<ArrayData, String> + Send,
) -> PyResult<Column> {
    if !matches!(
        input.0.data_type(),
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
    ) {
        return Err(PyTypeError::new_err(
            "expected an Arrow string, large_string or string_view array",
        ));
    }
    let array = make_array(input.0);
    // Keep the imported owner alive until Python is reattached, including on error.
    py.detach(|| {
        let rows: Rows<'_> = match array.data_type() {
            DataType::Utf8 => Box::new(array.as_string::<i32>().iter()),
            DataType::LargeUtf8 => {
                let values = array.as_string::<i64>();
                if let Some((row, _)) = values
                    .value_offsets()
                    .windows(2)
                    .enumerate()
                    .find(|(i, w)| w[1] - w[0] > i64::from(u32::MAX) && values.is_valid(*i))
                {
                    return Err(format!(
                        "row {row}: DAX source exceeds the 32-bit byte span limit"
                    ));
                }
                Box::new(values.iter())
            }
            _ => Box::new(array.as_string_view().iter()),
        };
        work(array.as_ref(), rows)
    })
    .map(PyArrowType)
    .map_err(PyValueError::new_err)
}

fn stripper() -> impl FnMut(&mut ParseArena, &str, &mut String, usize) -> Result<(), String> {
    let mut before = Vec::new();
    move |arena, source, out, _| {
        lex_into(source, Default::default(), arena);
        arena
            .strip_comments_into(source, out)
            .map_err(|code| format!("{}: cannot strip comments past lexer limit", code.as_str()))?;
        if source.len() != out.len() {
            // Parsing alone cannot detect e.g. two minus signs becoming a line comment.
            before.clear();
            before.extend(arena.tokens.iter().map(|t| (t.kind, t.span)));
            lex_into(out, Default::default(), arena);
            if !before
                .iter()
                .map(|(k, s)| (*k, s.text(source)))
                .eq(arena.tokens.iter().map(|t| (t.kind, t.span.text(out))))
            {
                return Err("removing comments would change DAX tokens".into());
            }
        }
        Ok(())
    }
}

fn write_rows<O: OffsetSizeTrait>(
    count: usize,
    rows: Rows<'_>,
    mut transform: impl FnMut(&mut ParseArena, &str, &mut String, usize) -> Result<(), String>,
) -> Result<ArrayData, String> {
    let mut result = GenericStringBuilder::<O>::with_capacity(count, 0);
    let mut arena = ParseArena::default();
    let mut out = String::new();
    for (i, row) in rows.enumerate() {
        if let Some(source) = row {
            let limit = if O::IS_LARGE {
                u32::MAX as usize
            } else {
                i32::MAX as usize - result.values_slice().len()
            };
            transform(&mut arena, source, &mut out, limit).map_err(|e| format!("row {i}: {e}"))?;
            if out.len() > limit {
                return Err(format!("row {i}: output exceeds Arrow offset limit"));
            }
            result.append_value(&out);
        } else {
            result.append_null();
        }
    }
    Ok(result.finish().into_data())
}

fn transform(
    py: Python<'_>,
    array: Column,
    operation: impl FnMut(&mut ParseArena, &str, &mut String, usize) -> Result<(), String> + Send,
) -> PyResult<Column> {
    batch(py, array, |a, rows| match a.data_type() {
        DataType::LargeUtf8 => write_rows::<i64>(a.len(), rows, operation),
        _ => write_rows::<i32>(a.len(), rows, operation),
    })
}

#[pyfunction]
fn strip_comments_arrow(py: Python<'_>, array: Column) -> PyResult<Column> {
    transform(py, array, stripper())
}

#[pyfunction]
fn strip_comments(source: String) -> PyResult<String> {
    check_source(&source)?;
    let mut out = String::new();
    stripper()(
        &mut ParseArena::default(),
        &source,
        &mut out,
        u32::MAX as usize,
    )
    .map_err(PyValueError::new_err)?;
    Ok(out)
}

#[pymodule]
mod _native {
    #[pymodule_export]
    use super::report::{extract_references, extract_references_arrow, validate, validate_arrow};
    #[pymodule_export]
    use super::rewrite::{
        apply_edits, quote_bracketed_name, quote_string_literal, quote_table_name,
        rename_references, rename_references_arrow,
    };
    #[pymodule_export]
    use super::{strip_comments, strip_comments_arrow};
}
