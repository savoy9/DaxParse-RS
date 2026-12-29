use super::*;
use crate::args::{Batch, kind_named};
use crate::render;
use dax_analysis::bindings::FINGERPRINT_VERSION;
use dax_core::{Document, ParseOptions, Severity};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::json;
use std::io::{BufRead, BufReader, Read};

// Value's default map visitor silently takes the last duplicate key.
struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Json;
        impl<'de> Visitor<'de> for Json {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON value")
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_str<E>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
                let mut items = Vec::new();
                while let Some(Unique(v)) = seq.next_element()? {
                    items.push(v);
                }
                Ok(Unique(Value::Array(items)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
                let mut obj = Object::new();
                while let Some(key) = map.next_key::<String>()? {
                    if obj.contains_key(&key) {
                        return Err(A::Error::custom(format!("duplicate field {key:?}")));
                    }
                    obj.insert(key, map.next_value::<Unique>()?.0);
                }
                Ok(Unique(Value::Object(obj)))
            }
        }
        d.deserialize_any(Json)
    }
}

// serde_json falls back to f64 on integer overflow. Validate numeric tokens
// against their shortest round-trip decimal before publishing passthrough.
fn decimal(text: &str) -> Option<(String, i32)> {
    let (mantissa, exp) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let fraction = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
    let digits = mantissa.trim_start_matches('-').replace('.', "");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some((String::new(), 0));
    }
    let significant = digits.trim_end_matches('0');
    let scale = exp
        .parse::<i32>()
        .ok()?
        .checked_sub(i32::try_from(fraction).ok()?)?
        .checked_add(i32::try_from(digits.len() - significant.len()).ok()?)?;
    Some((significant.into(), scale))
}

fn check_numbers(line: &[u8]) -> io::Result<()> {
    // The line is already valid JSON. Skip quoted keys and strings, including
    // escaped quotes; only compare numeric lexemes, never DAX literals.
    let mut quoted = false;
    let mut i = 0;
    while i < line.len() {
        match line[i] {
            b'"' => quoted = !quoted,
            b'\\' if quoted => i += 1,
            b'-' | b'0'..=b'9' if !quoted => {
                let start = i;
                while i < line.len()
                    && matches!(line[i], b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E')
                {
                    i += 1;
                }
                let raw = std::str::from_utf8(&line[start..i]).unwrap();
                let number: serde_json::Number = serde_json::from_str(raw)?;
                if number.is_f64()
                    && ((!raw.contains(['.', 'e', 'E']) && raw != "-0")
                        || decimal(raw) != decimal(&number.to_string()))
                {
                    return Err(invalid(
                        "number cannot round-trip through a supported numeric type",
                    ));
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

struct Projection<'a>(&'a Batch);

impl<'de> Visitor<'de> for Projection<'_> {
    type Value = Object;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Object, A::Error> {
        let mut seen = std::collections::HashSet::new();
        let mut object = Object::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(A::Error::custom(format!("duplicate field {key:?}")));
            }
            let keep = self.0.keep_all || self.0.keep.contains(&key);
            let value = if keep {
                let raw = map.next_value::<&serde_json::value::RawValue>()?.get();
                let value = serde_json::from_str::<Unique>(raw).map_err(A::Error::custom)?;
                check_numbers(raw.as_bytes()).map_err(A::Error::custom)?;
                value.0
            } else if key == self.0.column() || Some(&key) == self.0.kind_column.as_ref() {
                map.next_value::<Value>()?
            } else {
                map.next_value::<serde::de::IgnoredAny>()?;
                continue;
            };
            object.insert(key, value);
        }
        Ok(object)
    }
}

fn parse(opt: &Options, line: &[u8]) -> io::Result<Row> {
    let b = &opt.batch;
    let mut parser =
        serde_json::Deserializer::from_str(std::str::from_utf8(line).map_err(invalid)?);
    let mut object = parser.deserialize_map(Projection(b))?;
    parser.end()?;
    let kind = if let Some(name) = &b.kind_column {
        object
            .get(name)
            .and_then(Value::as_str)
            .and_then(kind_named)
            .ok_or_else(|| invalid(format!("missing or unknown kind in {name:?}")))?
    } else {
        opt.kind
    };
    let source = match object.get(b.column()) {
        Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        _ => {
            return Err(invalid(format!(
                "expected string or null in {:?}",
                b.column()
            )));
        }
    };
    if !b.keep_all {
        for key in &b.keep {
            if !object.contains_key(key) {
                return Err(invalid(format!("missing field {key:?}")));
            }
        }
        object.retain(|name, _| b.keep.contains(name));
    }
    Ok(Row {
        source,
        kind,
        keep: object,
    })
}

pub(super) fn read(job: &mut Job, name: &str, reader: impl Read) -> io::Result<()> {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut number = 0;
    let mut rows = Vec::new();
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n != 0 {
            number += 1;
            job.bytes += n as u64;
            rows.push(
                parse(job.options, &line).map_err(|e| invalid(format!("line {number}: {e}")))?,
            );
        }
        if rows.len() == job.options.batch.size() || n == 0 {
            if !rows.is_empty() {
                let columns = if job.options.format.arrow() {
                    passthrough::encode(
                        &rows,
                        &mut job.keep_schema,
                        number - rows.len() + 1,
                        job.options.batch.column(),
                    )?
                } else {
                    Vec::new()
                };
                job.submit(name, &rows, columns)?;
                rows.clear();
            }
            if n == 0 {
                break;
            }
        }
    }
    Ok(())
}

fn absent(opt: &Options, name: &str, kind: SourceKind) -> Value {
    let mut row = json!({
        "schemaVersion": render::SCHEMA_VERSION, "input": name, "command": opt.command,
        "sourceKind": format!("{kind:?}"), "offsetUnit": opt.unit, "valid": null, "status":"null",
    });
    if opt.include_source {
        row["source"] = Value::Null;
    }
    if opt.selection.diagnostics {
        row["diagnostics"] = Value::Null;
    }
    if opt.selection.refs {
        row["refs"] = Value::Null;
    }
    match opt.command {
        Command::Tokens => row["tokens"] = Value::Null,
        Command::Tree => row["tree"] = Value::Null,
        _ => {}
    }
    for key in opt.selection.fields() {
        row[key] = Value::Null;
    }
    if let Some(keys) = opt.selection.fingerprints {
        row["fingerprintVersion"] = json!(FINGERPRINT_VERSION);
        if keys.template {
            row["placeholders"] = Value::Null;
        }
    }
    row
}

fn merge(batch: &Batch, row: &Row, fields: Object, index: u64) -> io::Result<Object> {
    let mut result = row.keep.clone();
    for (key, value) in fields
        .into_iter()
        .chain([("row_index".into(), index.into())])
    {
        let key = batch.generated(&key);
        if result.insert(key.clone(), value).is_some() {
            return Err(invalid(format!(
                "row_index {index}: column collision {key:?}; use --prefix"
            )));
        }
    }
    Ok(result)
}

pub(super) fn report(
    opt: &Options,
    name: &str,
    rows: &[Row],
    base: u64,
    counts: &mut Counts,
) -> io::Result<Vec<u8>> {
    let mut doc: Option<Document> = None;
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let index = base + i as u64;
        let (value, warnings) = if let Some(source) = &row.source {
            let doc = match &mut doc {
                Some(d) if d.options().source_kind == row.kind => {
                    d.update(source.clone()).map_err(worker_failure)?;
                    d
                }
                _ => doc.insert(
                    Document::parse(
                        source.clone(),
                        ParseOptions {
                            source_kind: row.kind,
                            ..Default::default()
                        },
                    )
                    .map_err(worker_failure)?,
                ),
            };
            let warnings = doc
                .diagnostics()
                .iter()
                .filter(|d| d.severity == Severity::Warning)
                .count();
            (render::batch_row(opt, name, doc)?, warnings)
        } else {
            (absent(opt, name, row.kind), 0)
        };
        counts.record(value["status"].as_str().unwrap(), warnings);
        let Value::Object(fields) = value else {
            unreachable!()
        };
        if opt.selection.fingerprints.is_some()
            && row
                .keep
                .contains_key(&opt.batch.generated("fingerprintError"))
        {
            return Err(invalid(format!(
                "row_index {index}: fingerprintError column collision"
            )));
        }
        serde_json::to_writer(&mut out, &merge(&opt.batch, row, fields, index)?)?;
        out.push(b'\n');
    }
    Ok(out)
}
