use super::*;
use arrow_array::{
    Array, BooleanArray, Float64Array, Int64Array, ListArray, NullArray, StringArray, StructArray,
    UInt64Array, cast::AsArray, types::*,
};
use arrow_buffer::{NullBuffer, OffsetBuffer};
use arrow_schema::{DataType, Field};
use std::sync::Arc;

pub(super) fn decode(a: &ArrayRef, i: usize) -> io::Result<Value> {
    if a.is_null(i) {
        return Ok(Value::Null);
    }
    let list = |items: ArrayRef| {
        (0..items.len())
            .map(|j| decode(&items, j))
            .collect::<io::Result<Vec<_>>>()
            .map(Value::Array)
    };
    let number = |v: f64| {
        if v.is_finite() {
            Ok(v.into())
        } else {
            Err(invalid("non-finite JSON number"))
        }
    };
    Ok(match a.data_type() {
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => {
            ipc::string(a, i).unwrap().into()
        }
        DataType::Boolean => a.as_boolean().value(i).into(),
        DataType::Int8 => a.as_primitive::<Int8Type>().value(i).into(),
        DataType::Int16 => a.as_primitive::<Int16Type>().value(i).into(),
        DataType::Int32 => a.as_primitive::<Int32Type>().value(i).into(),
        DataType::Int64 => a.as_primitive::<Int64Type>().value(i).into(),
        DataType::UInt8 => a.as_primitive::<UInt8Type>().value(i).into(),
        DataType::UInt16 => a.as_primitive::<UInt16Type>().value(i).into(),
        DataType::UInt32 => a.as_primitive::<UInt32Type>().value(i).into(),
        DataType::UInt64 => a.as_primitive::<UInt64Type>().value(i).into(),
        DataType::Float32 => number(a.as_primitive::<Float32Type>().value(i).into())?,
        DataType::Float64 => number(a.as_primitive::<Float64Type>().value(i))?,
        DataType::List(_) => list(a.as_list::<i32>().value(i))?,
        DataType::LargeList(_) => list(a.as_list::<i64>().value(i))?,
        DataType::FixedSizeList(_, _) => list(a.as_fixed_size_list().value(i))?,
        DataType::Struct(fields) => {
            let mut object = Object::new();
            for (f, child) in fields.iter().zip(a.as_struct().columns()) {
                if object.insert(f.name().clone(), decode(child, i)?).is_some() {
                    return Err(invalid("duplicate struct field"));
                }
            }
            Value::Object(object)
        }
        t => return Err(invalid(format!("unsupported JSON passthrough type {t}"))),
    })
}

// Each value retains its original line through nested list/struct projection.
type Cell<'a> = (usize, &'a Value);

fn field(key: &str, a: &ArrayRef) -> FieldRef {
    Arc::new(Field::new(key, a.data_type().clone(), true))
}

fn column(cells: &[Cell], expected: Option<&DataType>) -> io::Result<ArrayRef> {
    let first = cells.iter().find(|(_, v)| !v.is_null()).map(|(_, v)| *v);
    let inferred = match first {
        Some(Value::String(_)) => DataType::Utf8,
        Some(Value::Bool(_)) => DataType::Boolean,
        Some(Value::Number(n)) if n.is_f64() => DataType::Float64,
        Some(Value::Number(_)) if cells.iter().any(|(_, v)| v.is_u64() && !v.is_i64()) => {
            DataType::UInt64
        }
        Some(Value::Number(_)) => DataType::Int64,
        Some(Value::Object(_)) => DataType::Struct(Default::default()),
        Some(Value::Array(_)) => {
            DataType::List(Arc::new(Field::new_list_field(DataType::Null, true)))
        }
        _ => DataType::Null,
    };
    let ty = expected.unwrap_or(&inferred);
    for &(line, v) in cells {
        if v.is_null() {
            continue;
        }
        let ok = match ty {
            DataType::Boolean => v.is_boolean(),
            DataType::Utf8 => v.is_string(),
            DataType::Int64 => v.is_i64(),
            DataType::UInt64 => v.is_u64(),
            DataType::Float64 => v.is_f64(),
            DataType::List(_) => v.is_array(),
            DataType::Struct(_) => v.is_object(),
            _ => false,
        };
        if !ok {
            return Err(invalid(format!("line {line}: incompatible value for {ty}")));
        }
    }
    let valid = || NullBuffer::from_iter(cells.iter().map(|(_, v)| !v.is_null()));
    Ok(match ty {
        DataType::Null => Arc::new(NullArray::new(cells.len())),
        DataType::Boolean => Arc::new(BooleanArray::from_iter(
            cells.iter().map(|(_, v)| v.as_bool()),
        )),
        DataType::Utf8 => Arc::new(StringArray::from_iter(
            cells.iter().map(|(_, v)| v.as_str()),
        )),
        DataType::Int64 => Arc::new(Int64Array::from_iter(cells.iter().map(|(_, v)| v.as_i64()))),
        DataType::UInt64 => Arc::new(UInt64Array::from_iter(
            cells.iter().map(|(_, v)| v.as_u64()),
        )),
        DataType::Float64 => Arc::new(Float64Array::from_iter(
            cells.iter().map(|(_, v)| v.as_f64()),
        )),
        DataType::List(child) => {
            let mut items = Vec::new();
            let mut offsets = vec![0i32];
            for &(line, value) in cells {
                if let Some(v) = value.as_array() {
                    items.extend(v.iter().map(|item| (line, item)));
                }
                offsets.push(i32::try_from(items.len()).map_err(invalid)?);
            }
            let a = column(&items, expected.map(|_| child.data_type()))?;
            Arc::new(
                ListArray::try_new(
                    field("item", &a),
                    OffsetBuffer::new(offsets.into()),
                    a,
                    Some(valid()),
                )
                .map_err(invalid)?,
            )
        }
        DataType::Struct(fields) => {
            let keys: Vec<&str> = if expected.is_some() {
                fields.iter().map(|f| f.name().as_str()).collect()
            } else {
                first
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect()
            };
            for &(line, value) in cells {
                if let Some(obj) = value.as_object()
                    && !obj.keys().map(String::as_str).eq(keys.iter().copied())
                {
                    return Err(invalid(format!(
                        "line {line}: extra or missing struct fields"
                    )));
                }
            }
            let mut children = Vec::new();
            let mut schema = Vec::new();
            for (i, key) in keys.into_iter().enumerate() {
                let values = cells
                    .iter()
                    .map(|&(line, value)| (line, &value[key]))
                    .collect::<Vec<_>>();
                let a = column(&values, expected.map(|_| fields[i].data_type()))?;
                schema.push(field(key, &a));
                children.push(a);
            }
            Arc::new(
                StructArray::try_new_with_length(
                    schema.into(),
                    children,
                    Some(valid()),
                    cells.len(),
                )
                .map_err(invalid)?,
            )
        }
        _ => unreachable!("only JSON-derived types"),
    })
}

pub(super) fn encode(
    rows: &[Row],
    schema: &mut Option<Vec<FieldRef>>,
    line: usize,
    source: &str,
) -> io::Result<Columns> {
    let keys: Vec<&String> = match schema.as_ref() {
        Some(fields) => fields.iter().map(|f| f.name()).collect(),
        None => rows[0].keep.keys().collect(),
    };
    for (i, row) in rows.iter().enumerate() {
        if !row.keep.keys().eq(keys.iter().copied()) {
            return Err(invalid(format!(
                "line {}: extra or missing passthrough fields",
                line + i
            )));
        }
    }
    let mut columns = Vec::new();
    for (i, key) in keys.into_iter().enumerate() {
        let values: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(j, row)| (line + j, &row.keep[key]))
            .collect();
        let expected = if key == source {
            Some(&DataType::Utf8)
        } else {
            schema.as_ref().map(|s| s[i].data_type())
        };
        let a = column(&values, expected).map_err(|e| invalid(format!("{key:?}: {e}")))?;
        columns.push((field(key, &a), a));
    }
    if schema.is_none() {
        *schema = Some(columns.iter().map(|(f, _)| f.clone()).collect());
    }
    Ok(columns)
}
