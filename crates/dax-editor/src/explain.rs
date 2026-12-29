use super::*;
use dax_core::{DiagCode as D, DiagnosticOwner as Owner, NodeId};

/// Evidence from the retained parse, without a grammar result. Spans are UTF-8 byte ranges.
#[derive(Debug)]
pub struct RecoveryExplanation {
    pub observed: TextSpan,
    pub related: Option<TextSpan>,
    pub hint: &'static str,
    /// Other raw diagnostic ordinals supported by the same recovery evidence.
    pub grouped: Vec<usize>,
}

#[derive(Debug)]
pub struct Explanation {
    pub observed: TextSpan,
    pub related: Option<TextSpan>,
    pub hint: &'static str,
    pub expected: Fact<Expectations>,
    /// Other raw diagnostic ordinals supported by the same recovery evidence.
    pub grouped: Vec<usize>,
}

impl Editor {
    /// Explain a zero-based diagnostic in the current revision without parsing a prefix.
    /// Set `group` to include related diagnostic ordinals. Use [`Self::explain`] for expectations.
    pub fn explain_recovery(
        &mut self,
        doc: &Document,
        index: usize,
        group: bool,
    ) -> Result<RecoveryExplanation, DocumentError> {
        self.cursor(doc, 0)?;
        recovery(doc.arena(), index, group)
    }

    /// Include grammar expectations at the observed span's start (one prefix parse).
    pub fn explain(
        &mut self,
        doc: &Document,
        index: usize,
        group: bool,
    ) -> Result<Explanation, DocumentError> {
        let evidence = self.explain_recovery(doc, index, group)?;
        Ok(Explanation {
            observed: evidence.observed,
            related: evidence.related,
            hint: evidence.hint,
            expected: grammar::at(
                doc.arena(),
                doc.source(),
                doc.options(),
                evidence.observed.start,
            ),
            grouped: evidence.grouped,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct ResultGap {
    pub block: NodeId,
    pub skipped: NodeId,
    pub body: TextSpan,
    pub retained_return: bool,
}

pub(super) fn result_gap(tree: &ParseArena, i: usize) -> Option<ResultGap> {
    let Owner::Token(t) = *tree.diagnostic_owners.get(i)? else {
        return None;
    };
    let token = tree.tokens[t.index()];
    if token.kind != K::ReturnKeyword || token.state != TokenState::Missing {
        return None;
    }
    let clause = tree.token_parent(t)?;
    let block = tree.nodes[clause.index()].parent?;
    if tree.nodes[block.index()].kind != N::VariableExpression
        || tree.nodes[tree.return_expression(block)?.index()].kind != N::MissingExpression
    {
        return None;
    }
    let (_, skipped) = *tree
        .skipped
        .iter()
        .find(|(_, id)| tree.nodes[id.index()].full_span.start == token.span.start)?;
    let children = tree.children(skipped);
    let first = tree.tokens[children.first()?.token()?.index()];
    let last = tree.tokens[children.last()?.token()?.index()];
    let retained_return = children
        .iter()
        .filter_map(|c| c.token())
        .any(|id| tree.tokens[id.index()].kind == K::ReturnKeyword);
    Some(ResultGap {
        block,
        skipped,
        body: TextSpan {
            start: first.span.start,
            length: last.span.end() - first.span.start,
        },
        retained_return,
    })
}

fn recovery(
    tree: &ParseArena,
    i: usize,
    group: bool,
) -> Result<RecoveryExplanation, DocumentError> {
    let d = tree.diagnostics.get(i).ok_or(DocumentError::InvalidRange)?;
    let mut observed = d.span;
    let mut related = None;
    let mut grouped = Vec::new();
    let hint = match d.code {
        D::ReturnExpected => {
            if let Some(gap) = result_gap(tree, i) {
                observed = gap.body;
                let initializer = tree.declarations(gap.block).last();
                related = initializer.map(|id| tree.trimmed_span(id));
                if group {
                    for (j, owner) in tree.diagnostic_owners.iter().enumerate() {
                        match *owner {
                            Owner::Trivia(n) if tree.structure(n) == Some(gap.skipped) => {
                                grouped.push(j)
                            }
                            Owner::Token(t)
                                if gap.retained_return
                                    && tree.tokens[t.index()].state == TokenState::Missing
                                    && tree.tokens[t.index()].kind == K::CloseParenToken
                                    && tree.tokens[t.index()].span.start
                                        == tree.nodes[gap.skipped.index()].full_span.start
                                    && tree.token_parent(t).is_some_and(|id| {
                                        tree.ancestors(id).any(|n| Some(n) == initializer)
                                    }) =>
                            {
                                grouped.push(j)
                            }
                            _ => {}
                        }
                    }
                }
                if gap.retained_return {
                    "Recovery skipped an existing RETURN. Check the preceding expression for an unmatched delimiter."
                } else {
                    "The declaration ends before this skipped text. A result expression needs RETURN before it."
                }
            } else {
                "A VAR block needs RETURN and a result expression. Check the initializer first."
            }
        }
        D::CloseBraceExpected | D::CloseParenExpected => {
            if let Owner::Token(t) = tree.diagnostic_owners[i] {
                related = tree
                    .token_parent(t)
                    .and_then(|p| tree.delimiters(p))
                    .map(|(open, _)| open)
                    .filter(|span| span.length != 0);
            }
            if related.is_some() {
                "The opening delimiter has no matching closer. Check where this expression should end."
            } else {
                "Check for a missing opening delimiter as well as the expected closer."
            }
        }
        D::UnterminatedQuotedIdentifier | D::UnterminatedBracketedIdentifier => {
            "The name has no closing delimiter. Check whether it swallowed following syntax."
        }
        D::UnexpectedTokensSkipped if !calls(tree, d.span.start).value.is_empty() => {
            "Unexpected text in an argument. Check for a missing operator or comma."
        }
        _ => d.code.default_message(),
    };
    Ok(RecoveryExplanation {
        observed,
        related,
        hint,
        grouped,
    })
}

#[cfg(feature = "_bindings")]
pub fn evidence(
    tree: &ParseArena,
    source: &str,
    options: dax_core::ParseOptions,
    index: usize,
    group: bool,
    span: impl Fn(TextSpan) -> (u32, u32),
) -> Result<Vec<String>, DocumentError> {
    let e = recovery(tree, index, group)?;
    let (start, len) = span(e.observed);
    let (other, width) = e.related.map(span).unwrap_or_default();
    let mut out = vec![
        e.hint.to_owned(),
        start.to_string(),
        len.to_string(),
        other.to_string(),
        width.to_string(),
        e.grouped.len().to_string(),
    ];
    out.extend(e.grouped.iter().map(usize::to_string));
    out.extend(bindings::expectations(
        tree,
        source,
        options,
        e.observed.start,
    ));
    Ok(out)
}
