use super::{View, products::Fields};
use crate::args::{Command, Options, Position, Unit};
use dax_core::{Document, DocumentError, TextSpan};
use dax_editor::{Confidence, Cursor, Decision, Definition, Editor, Expectations, Fact};
use serde_json::{Value, json};
use std::io::{self, Write};

pub(super) fn collect(
    options: &Options,
    view: &View<'_>,
    doc: &Document,
    fields: &mut Fields,
) -> Result<Option<Decision>, DocumentError> {
    let mut editor = Editor::new(doc);
    let args = &options.editor;
    if let Some(position) = &args.position {
        let byte = match *position {
            Position::Line(line, column) => view.lines().byte_offset(line, column),
            Position::Offset(n) if view.unit == Unit::Utf16 => {
                view.lines().mapper().utf16_to_byte(n)
            }
            Position::Offset(n) => Some(n),
        }
        .ok_or(DocumentError::InvalidRange)?;
        let cursor = editor.cursor(doc, byte)?;
        if let Some(name) = &args.to {
            return editor.rename(doc, &cursor, name).map(Some);
        }
        fields.insert("context", context(view, doc, &mut editor, &cursor, byte)?);
    } else {
        let count = doc.diagnostics().len();
        if options.command == Command::Fix {
            let i = args.diagnostic.expect("validated fix index");
            fields.insert("diagnostic", json!(i));
            return editor.correction(doc, i).map(Some);
        }
        let indices = args.diagnostic.map_or(0..count, |i| i..i + 1);
        let mut explanations = Vec::new();
        for i in indices {
            let e = editor.explain(doc, i, true)?;
            let suggestion = match editor.correction(doc, i)? {
                Decision::Proposed(p) => Some(
                    p.changes()
                        .iter()
                        .map(|change| {
                            format!(
                                "Insert {:?} at {} {}",
                                change.replacement,
                                view.unit.label(),
                                view.span(change.span).start
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
                Decision::Refused(_) => None,
            };
            explanations.push(json!({
                "index": i, "hint": e.hint, "observed": view.span(e.observed),
                "related": e.related.map(|s| view.span(s)), "grouped": e.grouped,
                "expected": expected(e.expected), "suggestion": suggestion
            }));
        }
        fields.insert("explanations", Value::Array(explanations));
    }
    Ok(None)
}

fn expected(fact: Fact<Expectations>) -> Value {
    let items = fact
        .value
        .items
        .iter()
        .map(|item| json!({"role": item.role, "spelling": item.spelling}))
        .collect::<Vec<_>>();
    json!({
        "confidence": format!("{:?}", fact.confidence),
        "canTerminate": fact.value.can_terminate,
        "items": (fact.confidence != Confidence::Unavailable).then_some(items)
    })
}

fn context(
    view: &View<'_>,
    doc: &Document,
    editor: &mut Editor,
    cursor: &Cursor,
    byte: u32,
) -> Result<Value, DocumentError> {
    let (line, column) = view
        .lines()
        .position(byte)
        .ok_or(DocumentError::InvalidRange)?;
    let offset = view
        .span(TextSpan {
            start: byte,
            length: 0,
        })
        .start;
    let neighbors = cursor.neighbors(doc)?.map(|token| {
        token.map(|t| json!({"kind": format!("{:?}", t.kind()), "span": view.span(t.span())}))
    });
    let calls = cursor.calls(doc)?;
    let frames = calls
        .value
        .iter()
        .map(|call| {
            json!({
                "callee": view.span(call.callee), "position": call.position,
                "slot": call.slot.map(|s| format!("{s:?}"))
            })
        })
        .collect::<Vec<_>>();
    let definition = editor.definition(doc, cursor)?;
    let (kind, declaration) = match definition.value {
        Definition::Local(span) => ("Local", Some(view.span(span))),
        Definition::External => ("External", None),
        Definition::Ambiguous => ("Ambiguous", None),
        Definition::Unknown => ("Unknown", None),
    };
    let spans = |fact: Fact<Vec<TextSpan>>| {
        json!({
            "confidence": format!("{:?}", fact.confidence),
            "spans": (fact.confidence != Confidence::Unavailable).then(|| {
                fact.value.into_iter().map(|s| view.span(s)).collect::<Vec<_>>()
            })
        })
    };
    Ok(json!({
        "line": line, "column": column, "offset": offset, "neighbors": neighbors,
        "expected": expected(cursor.expectations(doc)?),
        "calls": {"confidence": format!("{:?}", calls.confidence),
                  "frames": (calls.confidence != Confidence::Unavailable).then_some(frames)},
        "definition": {"confidence": format!("{:?}", definition.confidence),
                       "kind": kind, "declaration": declaration},
        "visible": spans(editor.visible(doc, cursor)?),
        "references": spans(editor.references(doc, cursor)?)
    }))
}

fn human_expected(fact: &Value, out: &mut dyn Write) -> io::Result<()> {
    write!(out, "expected ({}):", fact["confidence"].as_str().unwrap())?;
    if let Some(items) = fact["items"].as_array() {
        for item in items {
            match item["spelling"].as_str() {
                Some(s) => write!(out, " {s:?}")?,
                None => write!(out, " <{}>", item["role"].as_str().unwrap())?,
            }
        }
        if fact["canTerminate"] == true {
            write!(out, " <end>")?;
        }
    }
    writeln!(out)
}

pub(super) fn human(fields: &Fields, out: &mut dyn Write) -> io::Result<()> {
    if let Some(c) = fields.get("context") {
        writeln!(
            out,
            "cursor {}:{} (offset {})",
            c["line"], c["column"], c["offset"]
        )?;
        human_expected(&c["expected"], out)?;
        for key in ["neighbors", "calls", "visible", "definition", "references"] {
            writeln!(out, "{key}: {}", c[key])?;
        }
    } else {
        let rows = fields["explanations"].as_array().unwrap();
        if rows.is_empty() {
            writeln!(out, "No diagnostics.")?;
        }
        for row in rows {
            writeln!(
                out,
                "diagnostic {}: {}",
                row["index"],
                row["hint"].as_str().unwrap()
            )?;
            writeln!(
                out,
                "  observed: {} related: {} grouped: {}",
                row["observed"], row["related"], row["grouped"]
            )?;
            write!(out, "  ")?;
            human_expected(&row["expected"], out)?;
            if let Some(suggestion) = row["suggestion"].as_str() {
                writeln!(out, "  verified: {suggestion}")?;
            }
        }
    }
    Ok(())
}
