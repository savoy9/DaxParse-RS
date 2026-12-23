use super::*;
use dax_core::{
    DiagCode as D, DiagnosticOwner as Owner, NodeId, ParseOptions, TextEdit, apply_edits, parse,
};
use explain::{ResultGap, result_gap};
use proposal::Candidate;

impl Editor {
    /// Select by index in the current raw report. Never accepts a detached diagnostic as authority.
    pub fn correction(&mut self, doc: &Document, index: usize) -> Result<Decision, DocumentError> {
        self.cursor(doc, 0)?;
        Ok(Decision::bind(
            doc,
            correction(doc.arena(), doc.source(), doc.options(), index)?,
        ))
    }
}

enum Repair {
    Closer(NodeId),
    Return(ResultGap),
    Name,
}

pub fn correction(
    tree: &ParseArena,
    source: &str,
    options: ParseOptions,
    i: usize,
) -> Result<Candidate, DocumentError> {
    let d = tree.diagnostics.get(i).ok_or(DocumentError::InvalidRange)?;
    let refuse = |reason| {
        Ok(Err(Refusal {
            reason,
            span: d.span,
        }))
    };
    let Owner::Token(id) = tree.diagnostic_owners[i] else {
        return refuse(Reason::Unsupported);
    };
    let t = tree.tokens[id.index()];
    let mut omission = None;
    let (repair, at, insert) = match d.code {
        D::ReturnExpected => {
            let Some(gap) = result_gap(tree, i) else {
                return refuse(Reason::AmbiguousPlacement);
            };
            // A lone word in ORDER BY can be a direction on an earlier
            // result, not the start of a result expression.
            let direction = tree
                .ancestors(gap.block)
                .any(|n| tree.nodes[n.index()].kind == N::OrderByClause)
                && tree.children(gap.skipped).len() == 1
                && tree.children(gap.skipped)[0]
                    .token()
                    .is_some_and(|id| tree.tokens[id.index()].kind == K::IdentifierToken);
            // T [A] [B] permits both T RETURN [A] [B] and T [A] RETURN [B].
            let split_member = neighbors(tree, gap.body.start).into_iter().all(|id| {
                id.is_some_and(|t| tree.tokens[t.index()].kind == K::BracketedIdentifierToken)
            });
            if gap.retained_return
                || split_member
                || direction
                || tree
                    .declarations(gap.block)
                    .any(|n| tree.nodes[n.index()].contains_recovery)
            {
                return refuse(Reason::AmbiguousPlacement);
            }
            let insert = if gap.body.start == d.span.start {
                " RETURN "
            } else {
                "RETURN "
            };
            (Repair::Return(gap), gap.body.start, insert)
        }
        D::CloseParenExpected | D::CloseBraceExpected if t.state == TokenState::Missing => {
            let Some(parent) = tree.token_parent(id) else {
                return refuse(Reason::Unverified);
            };
            // A run attached to the following token is outside the list's
            // descendants even when it lies before the diagnostic insertion.
            if tree.skipped.iter().any(|&(_, run)| {
                let span = tree.nodes[run.index()].full_span;
                span.start < d.span.start && span.end() > t.span.start
            }) {
                return refuse(Reason::AmbiguousPlacement);
            }
            let list = tree.children(parent);
            if tree.nodes[parent.index()].kind == N::ArgumentList
                && let [.., comma, arg, _] = list
                && comma.token().is_some_and(|c| {
                    let token = tree.tokens[c.index()];
                    token.kind == K::CommaToken && token.span.end() == d.span.start
                })
                && let Some(expr) = arg.node().and_then(|a| tree.expression(a))
                && tree.nodes[expr.index()].kind == N::MissingExpression
            {
                omission = Some(expr);
            }
            // F(-1 may also be F()-1. An enclosing list can claim the
            // comma instead, even without an enclosing pair of delimiters.
            if !matches!(
                tree.nodes[parent.index()].kind,
                N::ArgumentList
                    | N::ParenthesizedExpression
                    | N::TableConstructorExpression
                    | N::RowConstructorExpression
            ) || tree.descendant_nodes(parent, true).any(|n| {
                Some(n) != omission
                    && matches!(
                        tree.nodes[n.index()].kind,
                        N::BinaryExpression
                            | N::PrefixUnaryExpression
                            | N::MembershipExpression
                            | N::MissingExpression
                            | N::SkippedTokens
                            | N::ArgumentList
                            | N::TableConstructorExpression
                            | N::RowConstructorExpression
                            | N::VariableExpression
                    )
            }) || tree.ancestors(parent).any(|n| {
                matches!(
                    tree.nodes[n.index()].kind,
                    N::ArgumentList
                        | N::TableConstructorExpression
                        | N::RowConstructorExpression
                        | N::ParenthesizedExpression
                        | N::ParameterList
                        | N::OrderByClause
                        | N::StartAtClause
                        | N::VisualGroupClause
                        | N::VisualTotalClause
                )
            }) {
                return refuse(Reason::AmbiguousPlacement);
            }
            (
                Repair::Closer(parent),
                d.span.start,
                t.kind.fixed_text().unwrap(),
            )
        }
        D::UnterminatedBracketedIdentifier | D::UnterminatedQuotedIdentifier => {
            let name = t.span.text(source);
            if t.state != TokenState::Unterminated
                || t.span.end() as usize != source.len()
                || name.len() <= 1
                || !name[1..].chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                return refuse(Reason::AmbiguousPlacement);
            }
            (
                Repair::Name,
                t.span.end(),
                if t.kind == K::QuotedIdentifierToken {
                    "'"
                } else {
                    "]"
                },
            )
        }
        _ => return refuse(Reason::Unsupported),
    };
    let span = TextSpan {
        start: at,
        length: 0,
    };
    let rewritten = apply_edits(
        source,
        &[TextEdit {
            span,
            replacement: insert,
        }],
    )?;
    let candidate = parse(&rewritten, options);
    let delta = insert.len() as u32;
    let mut exposed = None;
    let restored = match repair {
        Repair::Name => candidate.tokens.iter().any(|n| {
            n.span.start == t.span.start
                && n.span.end() == at + delta
                && n.state == TokenState::Terminated
                && n.kind == t.kind
        }),
        Repair::Closer(p) => {
            let open = tree.trimmed_span(p).start;
            candidate
                .descendant_nodes(candidate.root().unwrap(), false)
                .any(|n| {
                    candidate.nodes[n.index()].kind == tree.nodes[p.index()].kind
                        && candidate.trimmed_span(n).start == open
                        && (omission.is_none()
                            || (candidate.children(n).len() == tree.children(p).len()
                                && candidate
                                    .children(n)
                                    .iter()
                                    .rev()
                                    .nth(1)
                                    .and_then(|c| c.node())
                                    .is_some_and(|arg| {
                                        candidate.nodes[arg.index()].kind == N::OmittedArgument
                                    })))
                        && candidate
                            .children(n)
                            .last()
                            .and_then(|c| c.token())
                            .is_some_and(|id| {
                                let close = candidate.tokens[id.index()];
                                close.kind == t.kind
                                    && close.span.start == at
                                    && close.state == TokenState::Terminated
                            })
                })
        }
        Repair::Return(gap) => {
            let body = TextSpan {
                start: at + delta,
                length: gap.body.length,
            };
            exposed = Some(body);
            candidate
                .descendant_nodes(candidate.root().unwrap(), false)
                .any(|n| {
                    candidate.nodes[n.index()].kind == N::VariableExpression
                        && candidate.trimmed_span(n).start == tree.trimmed_span(gap.block).start
                        && candidate.return_expression(n).is_some_and(|id| {
                            let range = candidate.trimmed_span(id);
                            range.start == body.start
                                && range.end() == body.end()
                                && candidate.nodes[id.index()].kind != N::MissingExpression
                                && candidate
                                    .descendant_nodes_and_tokens(id, false)
                                    .filter_map(|c| c.token())
                                    .map(|t| candidate.tokens[t.index()])
                                    .any(|t| {
                                        t.state == TokenState::Terminated
                                            && (t.kind.is_identifier()
                                                || t.kind.is_literal()
                                                || matches!(
                                                    t.kind,
                                                    K::TotalKeyword | K::OpenBraceToken
                                                ))
                                    })
                                && !candidate.skipped.iter().any(|(_, run)| {
                                    let s = candidate.nodes[run.index()].full_span;
                                    s.start < body.end() && s.end() > body.start
                                })
                        })
                })
        }
    };
    if !restored || !preserved(tree, &candidate, i, at, delta, exposed, omission) {
        return refuse(Reason::Unverified);
    }
    Ok(Ok(vec![Change {
        span,
        replacement: insert.to_owned(),
    }]))
}

fn preserved(
    old: &ParseArena,
    new: &ParseArena,
    index: usize,
    at: u32,
    delta: u32,
    exposed: Option<TextSpan>,
    omission: Option<NodeId>,
) -> bool {
    let shifted = |p: u32| if p < at { p } else { p + delta };
    // Require the same ordered diagnostic stream outside the repaired region,
    // including duplicates and zero-width errors. Only recognized, formerly
    // skipped tokens can acquire new diagnostics.
    let mut expected = old.diagnostics.iter().enumerate().filter_map(|(i, d)| {
        if i == index
            || (d.code == D::ExpressionExpected
                && omission.is_some_and(|n| old.diagnostic_owners[i] == Owner::Node(n)))
            || exposed.is_some_and(|r| at <= d.span.start && shifted(d.span.end()) <= r.end())
        {
            return None;
        }
        let mut d = *d;
        d.span.start = shifted(d.span.start);
        Some(d)
    });
    for d in &new.diagnostics {
        if exposed.is_some_and(|r| {
            r.start <= d.span.start
                && d.span.end() <= r.end()
                && d.code != D::ReturnExpected
                && d.code != D::UnexpectedTokensSkipped
                && d.code != D::UnexpectedContentAfterExpression
        }) {
            continue;
        }
        if expected.next() != Some(*d) {
            return false;
        }
    }
    if expected.next().is_some() {
        return false;
    }
    let signature = |tree: &ParseArena, i: usize| {
        tree.token_parent(TokenId::new(i as u32).unwrap())
            .map(|id| tree.nodes[id.index()].kind)
    };
    let mut next =
        new.tokens.iter().enumerate().filter(|(_, t)| {
            t.span.length != 0 && !(at <= t.span.start && t.span.start < at + delta)
        });
    for (i, t) in old
        .tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| t.span.length != 0)
    {
        let Some((j, u)) = next.next() else {
            return false;
        };
        if t.kind != u.kind || shifted(t.span.start) != u.span.start {
            return false;
        }
        if exposed.is_some_and(|s| s.start <= u.span.start && u.span.end() <= s.end()) {
            if signature(new, j) == Some(N::SkippedTokens) {
                return false;
            }
        } else if signature(old, i) != signature(new, j)
            || (t.state == TokenState::Terminated && t.span.length != u.span.length)
        {
            return false;
        }
    }
    next.next().is_none()
}
