//! One flat response per operation. Only enum labels and fixed diagnostic
//! codes are interpolated directly; all source-derived strings use `quoted`.
use dax_core::{LineIndex, NodeId, ParseArena, TextSpan, Token, TokenState};
use std::fmt::Write;

fn quoted(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\0'..='\u{1f}' => write!(out, "\\u{:04x}", c as u32).unwrap(),
            _ => out.push(c),
        }
    }
    out.push('"');
}

fn span(out: &mut String, s: TextSpan, index: &LineIndex<'_>) {
    let (start, length) = index.mapper().span_to_utf16(s).unwrap();
    write!(out, r#""start":{start},"length":{length}"#).unwrap();
}

fn array<T>(
    out: &mut String,
    items: impl Iterator<Item = T>,
    mut item: impl FnMut(&mut String, T),
) {
    out.push('[');
    for (i, value) in items.enumerate() {
        if i != 0 {
            out.push(',');
        }
        out.push('{');
        item(out, value);
        out.push('}');
    }
    out.push(']');
}

pub fn diagnostics(arena: &ParseArena, index: &LineIndex<'_>) -> String {
    let mut out = String::new();
    write_diagnostics(&mut out, arena, index);
    out
}

fn write_diagnostics(out: &mut String, arena: &ParseArena, index: &LineIndex<'_>) {
    array(out, arena.diagnostics(), |out, d| {
        let (line, column) = index.position(d.span.start).unwrap();
        span(out, d.span, index);
        write!(
            out,
            r#","code":"{}","severity":"{:?}","line":{line},"column":{column}"#,
            d.code.as_str(),
            d.severity
        )
        .unwrap();
    })
}

pub fn references(arena: &ParseArena, index: &LineIndex<'_>) -> String {
    let mut out = String::new();
    array(&mut out, arena.references(index.source()), |out, r| {
        span(out, arena.trimmed_span(r.node), index);
        write!(out, r#","kind":"{:?}","name":"#, r.kind).unwrap();
        quoted(out, &r.name);
        if let Some(qualifier) = r.qualifier {
            out.push_str(",\"qualifier\":");
            quoted(out, &qualifier);
        }
    });
    out
}

pub fn node(arena: &ParseArena, index: &LineIndex<'_>, id: NodeId) -> String {
    let n = arena.nodes[id.index()];
    let (start, length) = index.mapper().span_to_utf16(n.full_span).unwrap();
    let mut out = String::from("{");
    span(&mut out, arena.trimmed_span(id), index);
    write!(out, r#","kind":"{:?}","fullStart":{start},"fullLength":{length},"containsDiagnostics":{},"containsRecovery":{}}}"#,
        n.kind, n.contains_diagnostics, n.contains_recovery).unwrap();
    out
}

pub fn comment(s: TextSpan, index: &LineIndex<'_>) -> String {
    let mut out = String::from("{");
    span(&mut out, s, index);
    out.push_str(",\"text\":");
    quoted(&mut out, s.text(index.source()));
    out.push('}');
    out
}

fn token(out: &mut String, t: &Token, index: &LineIndex<'_>) {
    span(out, t.span, index);
    write!(
        out,
        r#","kind":"{:?}","kindId":{},"isTerminated":{},"isTerminalRecovery":{},"valueText":"#,
        t.kind,
        t.kind as u8,
        t.state != TokenState::Unterminated,
        t.state == TokenState::TerminalRecovery
    )
    .unwrap();
    quoted(out, &t.value_text(index.source()));
}

pub fn lex(arena: &ParseArena, index: &LineIndex<'_>) -> String {
    // Dense inputs average ~126 bytes/token. Avoid repeated doubling and
    // a second full response copy in non-shrinking WASM linear memory.
    let mut out = String::with_capacity(128 * arena.tokens.len() + index.source().len());
    out.push_str(r#"{"tokens":"#);
    array(&mut out, arena.tokens.iter(), |out, t| token(out, t, index));
    out.push_str(r#","diagnostics":"#);
    write_diagnostics(&mut out, arena, index);
    out.push('}');
    out
}

pub fn facts(t: &Token, index: &LineIndex<'_>) -> String {
    let mut out = String::from("{");
    token(&mut out, t, index);
    let k = t.kind;
    write!(out, r#","isKeyword":{},"isIdentifier":{},"isLiteral":{},"isBinaryOperator":{},"isPrefixUnaryOperator":{},"isRightAssociative":{},"binaryPrecedence":{}}}"#,
        k.is_keyword(), k.is_identifier(), k.is_literal(), k.is_binary_operator(),
        k.is_prefix_unary_operator(), k.is_right_associative(), k.binary_precedence()).unwrap();
    out
}
