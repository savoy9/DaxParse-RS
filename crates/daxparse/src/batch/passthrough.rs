use super::*;
use arrow_array::{
    Array, BooleanArray, FixedSizeListArray, Float64Array, GenericListArray, GenericListViewArray,
    Int64Array, ListArray, MapArray, NullArray, OffsetSizeTrait, PrimitiveArray, RunArray,
    StringArray, StructArray, UInt64Array, UnionArray, cast::AsArray, downcast_run_array, types::*,
};
use arrow_buffer::{NullBuffer, OffsetBuffer};
use arrow_data::ArrayData;
use arrow_schema::{DataType, Field};
use std::sync::Arc;

pub(super) fn check_names(ty: &DataType) -> io::Result<()> {
    use DataType::*;
    match ty {
        Struct(fields) => {
            let mut seen = std::collections::HashSet::new();
            for field in fields {
                if !seen.insert(field.name()) {
                    return Err(invalid(format!(
                        "duplicate struct field {:?}",
                        field.name()
                    )));
                }
                check_names(field.data_type())?;
            }
        }
        List(f)
        | LargeList(f)
        | FixedSizeList(f, _)
        | ListView(f)
        | LargeListView(f)
        | Map(f, _)
        | RunEndEncoded(_, f) => check_names(f.data_type())?,
        Dictionary(_, values) => check_names(values)?,
        Union(fields, _) => {
            for (_, f) in fields.iter() {
                check_names(f.data_type())?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn compact_list<O: OffsetSizeTrait>(
    list: &GenericListArray<O>,
    field: &FieldRef,
) -> io::Result<ArrayRef> {
    let offsets = list.offsets();
    let base = offsets[0].as_usize();
    let values = list
        .values()
        .slice(base, offsets[list.len()].as_usize() - base);
    Ok(Arc::new(
        GenericListArray::<O>::try_new(
            field.clone(),
            OffsetBuffer::from_lengths(offsets.lengths()),
            compact(&values)?,
            list.nulls().cloned(),
        )
        .map_err(invalid)?,
    ))
}

fn compact_struct(s: &StructArray) -> io::Result<StructArray> {
    let columns = s.columns().iter().map(compact).collect::<io::Result<_>>()?;
    StructArray::try_new_with_length(s.fields().clone(), columns, s.nulls().cloned(), s.len())
        .map_err(invalid)
}

// take creates new empty arrays for unselected union children, even inside
// nested unions. IPC files require the same dictionary on every slice.
fn preserve_dictionaries(data: &ArrayData, source: &ArrayData) -> io::Result<ArrayData> {
    if matches!(data.data_type(), DataType::Dictionary(..)) {
        return Ok(if data.is_empty() {
            source.slice(0, 0)
        } else {
            data.clone()
        });
    }
    if data.child_data().is_empty() {
        return Ok(data.clone());
    }
    let children = data
        .child_data()
        .iter()
        .zip(source.child_data())
        .map(|(child, original)| preserve_dictionaries(child, original))
        .collect::<io::Result<_>>()?;
    data.clone()
        .into_builder()
        .child_data(children)
        .build()
        .map_err(invalid)
}

fn compact_union(a: &UnionArray) -> io::Result<ArrayRef> {
    // Sparse slices already slice their children. Dense slices retain every
    // child, so gather the referenced rows and rebase their offsets first.
    let gathered;
    let a = if a.is_dense() && !a.fields().is_empty() {
        let indices = UInt64Array::from_iter_values(0..a.len() as u64);
        let taken = arrow_select::take::take(a, &indices, None).map_err(invalid)?;
        gathered = arrow_array::make_array(preserve_dictionaries(&taken.to_data(), &a.to_data())?);
        gathered.as_union()
    } else {
        a
    };
    let children = a
        .fields()
        .iter()
        .map(|(id, _)| compact(a.child(id)))
        .collect::<io::Result<_>>()?;
    Ok(Arc::new(
        UnionArray::try_new(
            a.fields().clone(),
            a.type_ids().clone(),
            a.offsets().cloned(),
            children,
        )
        .map_err(invalid)?,
    ))
}

fn compact_runs<R: RunEndIndexType>(a: &RunArray<R>) -> io::Result<ArrayRef> {
    let ends = PrimitiveArray::<R>::from_iter_values(a.run_ends().sliced_values());
    let values = compact(&a.values_slice())?;
    let runs = RunArray::try_new(&ends, values.as_ref()).map_err(invalid)?;
    // try_new supplies default child fields; keep the original names and metadata.
    let data = runs
        .into_data()
        .into_builder()
        .data_type(a.data_type().clone())
        .build()
        .map_err(invalid)?;
    Ok(arrow_array::make_array(data))
}

fn compact_list_view<O: OffsetSizeTrait>(a: &GenericListViewArray<O>) -> io::Result<ArrayRef> {
    // Views can overlap or occur out of order. Pack their union once and
    // retain each row's original size and position in the output.
    let mut order: Vec<_> = (0..a.len()).collect();
    order.sort_unstable_by_key(|&i| a.value_offset(i));
    let mut offsets = vec![O::default(); a.len()];
    let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
    let mut written = 0;
    for i in order {
        let start = a.value_offset(i).as_usize();
        let end = start + a.value_size(i).as_usize();
        if start == end {
            continue;
        }
        if let Some(last) = spans.last_mut()
            && last.end >= start
        {
            offsets[i] = O::usize_as(written - (last.end - start));
            written += end.saturating_sub(last.end);
            last.end = end.max(last.end);
        } else {
            offsets[i] = O::usize_as(written);
            written += end - start;
            spans.push(start..end);
        }
    }
    let parts: Vec<_> = spans
        .iter()
        .map(|r| a.values().slice(r.start, r.len()))
        .collect();
    let child = if parts.is_empty() {
        a.values().slice(0, 0)
    } else {
        arrow_select::concat::concat(&parts.iter().map(|a| a.as_ref()).collect::<Vec<_>>())
            .map_err(invalid)?
    };
    Ok(Arc::new(
        GenericListViewArray::try_new(
            a.value_field().clone(),
            offsets.into(),
            a.sizes().clone(),
            compact(&child)?,
            a.nulls().cloned(),
        )
        .map_err(invalid)?,
    ))
}

// IPC writes every backing buffer of a view, even for a one-row slice.
// Slice list children before compacting, or every part repeats the whole input.
pub(super) fn compact(a: &ArrayRef) -> io::Result<ArrayRef> {
    let nulls = a.nulls().cloned();
    Ok(match a.data_type() {
        DataType::Utf8View => Arc::new(a.as_string_view().gc()),
        DataType::BinaryView => Arc::new(a.as_binary_view().gc()),
        DataType::Struct(_) => Arc::new(compact_struct(a.as_struct())?),
        DataType::Union(_, _) => compact_union(a.as_union())?,
        DataType::RunEndEncoded(_, _) => downcast_run_array!(
            a => compact_runs(a)?,
            ty => return Err(invalid(format!("invalid run end type {ty}")))
        ),
        DataType::List(f) => compact_list(a.as_list::<i32>(), f)?,
        DataType::LargeList(f) => compact_list(a.as_list::<i64>(), f)?,
        DataType::ListView(_) => compact_list_view(a.as_list_view::<i32>())?,
        DataType::LargeListView(_) => compact_list_view(a.as_list_view::<i64>())?,
        DataType::FixedSizeList(f, size) => Arc::new(
            FixedSizeListArray::try_new_with_length(
                f.clone(),
                *size,
                compact(a.as_fixed_size_list().values())?,
                nulls,
                a.len(),
            )
            .map_err(invalid)?,
        ),
        DataType::Map(f, sorted) => {
            let map = a.as_map();
            let offsets = map.offsets();
            let base = offsets[0] as usize;
            let entries = map.entries().slice(base, offsets[a.len()] as usize - base);
            Arc::new(
                MapArray::try_new(
                    f.clone(),
                    OffsetBuffer::from_lengths(offsets.lengths()),
                    compact_struct(&entries)?,
                    nulls,
                    *sorted,
                )
                .map_err(invalid)?,
            )
        }
        _ => a.clone(),
    })
}

pub(super) fn decode(a: &ArrayRef, i: usize) -> io::Result<Value> {
    if a.data_type() == &DataType::Null || a.is_null(i) {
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
        DataType::ListView(_) => list(a.as_list_view::<i32>().value(i))?,
        DataType::LargeListView(_) => list(a.as_list_view::<i64>().value(i))?,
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
