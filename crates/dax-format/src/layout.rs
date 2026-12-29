use crate::{
    FormatOptions,
    names::Word,
    trivia::{self, Break, Writer},
};
use alloc::{string::String, vec::Vec};
use dax_core::{Document, NodeId, NodeKind as N, ParseArena, TaggedChild, TokenId, TokenKind as K};

fn space(tree: &ParseArena, i: usize, compact: bool) -> bool {
    use K::*;
    if i == 0 {
        return false;
    }
    let prev = tree.tokens[i - 1].kind;
    let next = tree.tokens[i].kind;
    let role = |index| {
        let id = tree
            .token_parent(TokenId::new(index as u32).unwrap())
            .unwrap();
        tree.nodes[id.index()].kind
    };
    match (prev, next) {
        (_, CommaToken | DotToken | ColonToken) | (DotToken | AtToken, _) => false,
        (OpenParenToken, CloseParenToken) | (OpenBraceToken, CloseBraceToken) => false,
        (TotalKeyword, BracketedIdentifierToken) => role(i - 1) == N::VisualTotalClause,
        (
            IdentifierToken | QuotedIdentifierToken | BracketedIdentifierToken,
            BracketedIdentifierToken,
        ) => false,
        (MinusToken, MinusToken) => true, // Never introduce a -- comment.
        (PlusToken | MinusToken, _) if role(i - 1) == N::PrefixUnaryExpression => false,
        (_, OpenParenToken) if role(i) == N::ArgumentList => !compact,
        (OpenParenToken, _) | (_, CloseParenToken) => !compact,
        _ => true,
    }
}

#[derive(Clone, Copy, Default)]
struct Measure {
    first: Option<usize>,
    width: usize,
    calls: u16,
    precedence: u8,
}

fn first(child: TaggedChild, measures: &[Measure]) -> Option<usize> {
    match child.node() {
        Some(id) => measures[id.index()].first,
        None => child.token().map(TokenId::index),
    }
}

// The arena is postorder. Compute flat widths once, including internal gaps
// but not leading trivia. A forced break propagates as a saturated width.
fn measure(doc: &Document, words: &[Word<'_>], options: FormatOptions) -> Vec<Measure> {
    let tree = doc.arena();
    let mut measures: Vec<Measure> = Vec::with_capacity(tree.nodes.len());
    for (index, node) in tree.nodes.iter().enumerate() {
        let children = tree.children(NodeId::new(index as u32).unwrap());
        let mut m = Measure::default();
        for &child in children {
            let Some(i) = first(child, &measures) else {
                continue;
            };
            if m.first.is_some() {
                let spaced = space(tree, i, options.compact_parentheses);
                m.width = m.width.saturating_add(trivia::gap_width(doc, i, spaced));
            } else {
                m.first = Some(i);
            }
            let width = if let Some(id) = child.node() {
                let sub = measures[id.index()];
                m.calls = m.calls.max(sub.calls);
                sub.width
            } else {
                trivia::width(&words[i].text)
            };
            m.width = m.width.saturating_add(width);
        }
        match node.kind {
            N::CallExpression => m.calls += 1,
            N::BinaryExpression | N::MembershipExpression => {
                m.precedence = tree.tokens[children[1].token().unwrap().index()]
                    .kind
                    .binary_precedence();
            }
            N::ArgumentList if words[m.first.unwrap()].force_list => m.width = usize::MAX,
            N::VariableExpression => m.width = usize::MAX,
            _ => {}
        }
        measures.push(m);
    }
    measures
}

#[derive(Clone, Copy, Default)]
struct Position {
    indent: usize,
    br: Break,
    trailing_comma: bool,
    // Same-precedence chains share a single continuation indent, including
    // the right-associative exponentiation case.
    continuation: Option<usize>,
}

pub(super) fn render(doc: &Document, options: FormatOptions, words: &[Word<'_>]) -> String {
    let tree = doc.arena();
    let measures = measure(doc, words, options);
    let mut writer = Writer::new(doc, options.leading_commas);
    let mut stack = Vec::new();
    stack.push((TaggedChild::from(tree.root().unwrap()), Position::default()));
    let mut next_gap = 0;
    while let Some((child, pos)) = stack.pop() {
        let Some(i) = first(child, &measures) else {
            continue;
        };
        if i == next_gap {
            let close = matches!(tree.tokens[i].kind, K::CloseParenToken | K::CloseBraceToken);
            writer.before(
                i,
                pos.indent,
                pos.br,
                space(tree, i, options.compact_parentheses),
                close,
            );
            next_gap += 1;
        }
        let Some(id) = child.node() else {
            writer.push(&words[i].text);
            continue;
        };
        let m = measures[id.index()];
        let broken = m.width == usize::MAX
            || m.width.saturating_add(usize::from(pos.trailing_comma))
                > options.line_width.saturating_sub(writer.column)
            || (tree.nodes[id.index()].kind == N::ArgumentList
                && trivia::gap_width(doc, i, false) == usize::MAX);
        let children = tree.children(id);
        let kind = tree.nodes[id.index()].kind;
        for (j, &part) in children.iter().enumerate().rev() {
            let mut p = Position {
                indent: pos.indent,
                // Carry a following separator down the right edge, e.g.
                // Argument -> CallExpression -> ArgumentList.
                trailing_comma: match children.get(j + 1) {
                    None => pos.trailing_comma,
                    Some(next) => next.token().is_some_and(|t| {
                        tree.tokens[t.index()].kind == K::CommaToken
                            && (!options.leading_commas || words[t.index()].joined)
                    }),
                },
                ..Position::default()
            };
            match kind {
                N::ArgumentList
                | N::ParameterList
                | N::TableConstructorExpression
                | N::RowConstructorExpression
                | N::ParenthesizedExpression
                    if broken =>
                {
                    if j > 0 && j + 1 < children.len() {
                        p.indent += 1;
                    }
                    if j == 1 || j + 1 == children.len() {
                        p.br = Break::Line;
                    } else if j > 1 {
                        let separator = if options.leading_commas {
                            part
                        } else {
                            children[j - 1]
                        };
                        if let Some(comma) = separator.token()
                            && !words[comma.index()].joined
                        {
                            p.br = Break::Line;
                        }
                    }
                }
                N::BinaryExpression | N::MembershipExpression
                    if broken || pos.continuation.is_some() =>
                {
                    let continuation = pos.continuation.unwrap_or(pos.indent + 1);
                    if j != 0 {
                        p.indent = continuation;
                    }
                    if j == 1 {
                        p.br = Break::Line;
                    } else if part
                        .node()
                        .is_some_and(|n| measures[n.index()].precedence == m.precedence)
                    {
                        p.continuation = Some(continuation);
                    }
                }
                N::VariableDeclaration | N::QueryVariableDefinition
                    if j == 3 && (broken || m.calls > 1) =>
                {
                    p.indent += 1;
                    p.br = Break::Line;
                }
                N::VariableExpression if j > 0 => {
                    p.br = if j + 1 == children.len() {
                        Break::Line
                    } else {
                        Break::Declaration
                    };
                }
                N::ReturnClause if j == 1 => {
                    p.indent += 1;
                    p.br = Break::Line;
                }
                N::DefineSection if j > 0 => {
                    p.indent += 1;
                    p.br = if j == 1 {
                        Break::Line
                    } else {
                        Break::Declaration
                    };
                }
                N::QueryCompilationUnit | N::VisualShapeClause | N::VisualAxisClause
                    if j > 0
                        && part.node().is_some_and(|n| {
                            matches!(
                                tree.nodes[n.index()].kind,
                                N::EvaluateStatement
                                    | N::VisualShapeClause
                                    | N::VisualAxisClause
                                    | N::VisualDensifyClause
                                    | N::OrderByClause
                            )
                        }) =>
                {
                    p.br = Break::Line;
                }
                N::EvaluateStatement if j > 1 => p.br = Break::Line,
                N::MeasureDefinition
                | N::ColumnDefinition
                | N::TableDefinition
                | N::MParameterDefinition
                | N::EntityDefinition
                | N::DefinitionAnnotation
                | N::FormulaDefinitionCompilationUnit
                | N::EvaluateStatement
                | N::LambdaExpression
                    if j > 0
                        && part.node().is_some_and(|n| {
                            tree.nodes[n.index()].kind == N::VariableExpression
                        }) =>
                {
                    p.indent += 1;
                    p.br = Break::Line;
                }
                _ => {}
            }
            stack.push((part, p));
        }
    }
    writer.finish()
}
