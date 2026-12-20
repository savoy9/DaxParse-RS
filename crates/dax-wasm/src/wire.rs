//! One flat response per operation. Only enum labels and fixed diagnostic
//! codes are interpolated directly; all source-derived strings use `quoted`.
use super::Text;
use dax_core::{
    LineIndex, NodeId, NodeKind, ParseArena, ReferenceKind, Severity, TextSpan, Token, TokenKind,
    TokenState,
};

// Exhaustive matches keep sparse kind IDs out of the wire protocol and
// require new variants to get a label without linking Debug formatting.
macro_rules! names {
    ($name:ident, $ty:ident, $($variant:ident),+ $(,)?) => {
        fn $name(value: $ty) -> &'static str {
            match value {
                $($ty::$variant => stringify!($variant)),+
            }
        }
    };
}

names!(severity, Severity, Hidden, Info, Warning, Error);
names! {
    reference_name, ReferenceKind, Table, Column, Measure, Function, Variable, Parameter,
}
names! {
    node_name, NodeKind,
    ParenthesizedExpression, PrefixUnaryExpression, BinaryExpression, MembershipExpression,
    CallExpression, LiteralExpression, IdentifierName, QuotedName, BracketedName, QualifiedName,
    DottedName, ArgumentList, Argument, OmittedArgument, VariableExpression, VariableDeclaration,
    ReturnClause, TableConstructorExpression, RowConstructorExpression, LambdaExpression,
    ParameterList, Parameter, ParameterTypeClause, TypeHint, SubtypeHint, PassingModeHint,
    DefaultValueClause, ExpressionCompilationUnit, UdfBodyCompilationUnit, QueryCompilationUnit,
    VisualCalculationCompilationUnit, FormulaDefinitionCompilationUnit, EvaluateStatement,
    OrderByClause, OrderByItem, StartAtClause, DefineSection, MeasureDefinition, ColumnDefinition,
    TableDefinition, QueryVariableDefinition, FunctionDefinition, MParameterDefinition,
    EntityDefinition, DefinitionAnnotation, VisualShapeClause, VisualAxisClause, VisualGroupClause,
    VisualTotalClause, VisualDensifyClause, SkippedTokens, MissingExpression, UnknownStatement,
}
names! {
    token_name, TokenKind,
    None, BadToken, EndOfFileToken, IdentifierToken, QuotedIdentifierToken, BracketedIdentifierToken,
    IntegerLiteralToken, DecimalLiteralToken, ScientificLiteralToken, DateLiteralToken,
    StringLiteralToken, DefineKeyword, EvaluateKeyword, OrderKeyword, ByKeyword, StartKeyword,
    AtKeyword, VarKeyword, ReturnKeyword, MeasureKeyword, ColumnKeyword, TableKeyword,
    FunctionKeyword, WithKeyword, VisualKeyword, ShapeKeyword, AxisKeyword, GroupKeyword,
    TotalKeyword, DensifyKeyword, InKeyword, NotKeyword, OpenParenToken, CloseParenToken,
    OpenBraceToken, CloseBraceToken, CommaToken, DotToken, AtToken, ColonToken, PlusToken,
    MinusToken, StarToken, SlashToken, CaretToken, AmpersandToken, EqualsToken, StrictEqualsToken,
    NotEqualsToken, LessThanToken, LessThanOrEqualsToken, GreaterThanToken, GreaterThanOrEqualsToken,
    AndAndToken, OrOrToken, LambdaArrowToken,
}

fn push_u32(out: &mut String, value: u32) {
    // At most ten digits, with no scratch allocation or UTF-8 validation.
    if value >= 10 {
        push_u32(out, value / 10);
    }
    out.push((b'0' + (value % 10) as u8) as char);
}

fn boolean(out: &mut String, value: bool) {
    out.push_str(if value { "true" } else { "false" });
}

fn quoted(out: &mut String, value: &str) {
    const HEX: &[u8] = b"0123456789abcdef";
    out.push('"');
    let mut start = 0;
    for (i, byte) in value.bytes().enumerate() {
        if byte >= 0x20 && byte != b'"' && byte != b'\\' {
            continue;
        }
        // Only ASCII bytes delimit runs, so these are UTF-8 boundaries.
        out.push_str(&value[start..i]);
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            _ => {
                out.push_str("\\u00");
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 15) as usize] as char);
            }
        }
        start = i + 1;
    }
    out.push_str(&value[start..]);
    out.push('"');
}

fn span(out: &mut String, s: TextSpan, text: Text<'_>) {
    let (start, length) = text.span(s);
    out.push_str(r#""start":"#);
    push_u32(out, start);
    out.push_str(r#","length":"#);
    push_u32(out, length);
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

pub fn parse_result(arena: &ParseArena, source: &str) -> String {
    let mut out = String::with_capacity(96 * arena.diagnostics.len() + 32);
    out.push_str(r#"{"valid":"#);
    boolean(&mut out, super::valid(arena));
    out.push_str(r#","diagnostics":"#);
    if arena.diagnostics.is_empty() {
        out.push_str("[]");
    } else {
        write_diagnostics(&mut out, arena, &LineIndex::new(source));
    }
    out.push('}');
    out
}

pub fn diagnostics(arena: &ParseArena, index: &LineIndex<'_>) -> String {
    let mut out = String::with_capacity(96 * arena.diagnostics.len() + 2);
    write_diagnostics(&mut out, arena, index);
    out
}

fn write_diagnostics(out: &mut String, arena: &ParseArena, index: &LineIndex<'_>) {
    array(out, arena.diagnostics(), |out, d| {
        let (line, column) = index.position(d.span.start).unwrap();
        span(out, d.span, Text::indexed(index));
        out.push_str(r#","code":""#);
        out.push_str(d.code.as_str());
        out.push_str(r#"","severity":""#);
        out.push_str(severity(d.severity));
        out.push_str(r#"","line":"#);
        push_u32(out, line);
        out.push_str(r#","column":"#);
        push_u32(out, column);
    })
}

pub fn references(arena: &ParseArena, text: Text<'_>) -> String {
    let mut refs = Vec::new();
    arena.references_into(arena.root().unwrap(), text.source, &mut refs);
    let mut out = String::with_capacity(80 * refs.len() + 2);
    array(&mut out, refs.into_iter(), |out, r| {
        span(out, arena.trimmed_span(r.node), text);
        out.push_str(r#","kind":""#);
        out.push_str(reference_name(r.kind));
        out.push_str(r#"","name":"#);
        quoted(out, &r.name);
        if let Some(qualifier) = r.qualifier {
            out.push_str(",\"qualifier\":");
            quoted(out, &qualifier);
        }
    });
    out
}

pub fn node(arena: &ParseArena, text: Text<'_>, id: NodeId) -> String {
    let n = arena.nodes[id.index()];
    let (start, length) = text.span(n.full_span);
    let mut out = String::with_capacity(192);
    out.push('{');
    span(&mut out, arena.trimmed_span(id), text);
    out.push_str(r#","kind":""#);
    out.push_str(node_name(n.kind));
    out.push_str(r#"","fullStart":"#);
    push_u32(&mut out, start);
    out.push_str(r#","fullLength":"#);
    push_u32(&mut out, length);
    out.push_str(r#","containsDiagnostics":"#);
    boolean(&mut out, n.contains_diagnostics);
    out.push_str(r#","containsRecovery":"#);
    boolean(&mut out, n.contains_recovery);
    out.push('}');
    out
}

pub fn comment(s: TextSpan, text: Text<'_>) -> String {
    let mut out = String::with_capacity(56 + s.length as usize);
    out.push('{');
    span(&mut out, s, text);
    out.push_str(",\"text\":");
    quoted(&mut out, s.text(text.source));
    out.push('}');
    out
}

fn token(out: &mut String, t: &Token, text: Text<'_>) {
    span(out, t.span, text);
    out.push_str(r#","kind":""#);
    out.push_str(token_name(t.kind));
    out.push_str(r#"","kindId":"#);
    push_u32(out, t.kind as u32);
    out.push_str(r#","isTerminated":"#);
    boolean(out, t.state != TokenState::Unterminated);
    out.push_str(r#","isTerminalRecovery":"#);
    boolean(out, t.state == TokenState::TerminalRecovery);
    out.push_str(r#","valueText":"#);
    quoted(out, &t.value_text(text.source));
}

pub fn lex(arena: &ParseArena, source: &str) -> String {
    // Dense inputs average ~126 bytes/token. Avoid repeated doubling and
    // a second full response copy in non-shrinking WASM linear memory.
    let mut out = String::with_capacity(128 * arena.tokens.len() + source.len());
    out.push_str(r#"{"tokens":"#);
    let mut tokens = |text: Text<'_>| {
        array(&mut out, arena.tokens.iter(), |out, t| token(out, t, text));
        out.push_str(r#","diagnostics":"#);
    };
    if arena.diagnostics.is_empty() {
        Text::with_source(source, tokens);
        out.push_str("[]");
    } else {
        let index = LineIndex::new(source);
        tokens(Text::indexed(&index));
        write_diagnostics(&mut out, arena, &index);
    }
    out.push('}');
    out
}

pub fn facts(t: &Token, text: Text<'_>) -> String {
    let mut out = String::with_capacity(320 + t.span.length as usize);
    out.push('{');
    token(&mut out, t, text);
    let k = t.kind;
    out.push_str(r#","isKeyword":"#);
    boolean(&mut out, k.is_keyword());
    out.push_str(r#","isIdentifier":"#);
    boolean(&mut out, k.is_identifier());
    out.push_str(r#","isLiteral":"#);
    boolean(&mut out, k.is_literal());
    out.push_str(r#","isBinaryOperator":"#);
    boolean(&mut out, k.is_binary_operator());
    out.push_str(r#","isPrefixUnaryOperator":"#);
    boolean(&mut out, k.is_prefix_unary_operator());
    out.push_str(r#","isRightAssociative":"#);
    boolean(&mut out, k.is_right_associative());
    out.push_str(r#","binaryPrecedence":"#);
    push_u32(&mut out, k.binary_precedence().into());
    out.push('}');
    out
}

#[test]
fn wire_preserves_decimal_width_and_json_escape_spelling() {
    let mut out = String::new();
    push_u32(&mut out, u32::MAX);
    quoted(&mut out, "aé\"\0\u{f}\\\n\u{1f}😀");
    assert_eq!(out, r#"4294967295"aé\"\u0000\u000f\\\u000a\u001f😀""#);
}
