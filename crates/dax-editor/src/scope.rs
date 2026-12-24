use super::*;
use dax_analysis::Declaration;
use dax_core::{DiagnosticOwner, NodeId, ReferenceKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Definition {
    Local(TextSpan),
    External,
    Ambiguous,
    Unknown,
}

pub(super) struct Scope<'a> {
    pub cache: &'a Cache,
    pub tree: &'a ParseArena,
    pub source: &'a str,
}

fn local(kind: N) -> bool {
    matches!(
        kind,
        N::VariableDeclaration | N::Parameter | N::QueryVariableDefinition | N::FunctionDefinition
    )
}

impl Scope<'_> {
    fn declarations(&self) -> &[Declaration] {
        self.cache.declarations(self.tree, self.source)
    }

    fn established(&self, d: &Declaration) -> bool {
        let Some(id) = NodeId::new(d.id - 1) else {
            return false;
        };
        let node = self.tree.nodes[id.index()];
        if !local(d.kind) {
            return false;
        }
        if !node.contains_recovery {
            return true;
        }
        // A damaged body need not invalidate a function header.
        d.kind == N::FunctionDefinition
            && self
                .tree
                .children(id)
                .get(2)
                .and_then(|c| c.token())
                .is_some_and(|t| self.tree.tokens[t.index()].state == TokenState::Terminated)
    }

    fn define_section(&self) -> Option<NodeId> {
        let tree = self.tree;
        let root = tree.root()?;
        if tree.nodes[root.index()].kind != N::QueryCompilationUnit {
            return None;
        }
        tree.children(root)
            .first()
            .and_then(|c| c.node())
            .filter(|id| tree.nodes[id.index()].kind == N::DefineSection)
    }

    fn enclosing_close(&self, run: NodeId) -> Option<TextSpan> {
        let tree = self.tree;
        let span = tree.nodes[run.index()].full_span;
        let parent = tree.token_parent(tree.trivia_owner(run)?)?;
        let (id, open, close) = tree.ancestors_and_self(parent).find_map(|id| {
            let (open, close) = tree.delimiters(id)?;
            (open.length != 0
                && close.length != 0
                && open.end() <= span.start
                && span.end() <= close.start)
                .then_some((id, open, close))
        })?;
        // Recovery can split a run at a comma or reuse an inner call's
        // closer. Balance all real tokens inside the claimed pair.
        let mut expected = Vec::new();
        for token in tree.descendant_tokens(id, true) {
            let t = tree.tokens[token.index()];
            if t.span.length == 0 || t.span.start < open.end() || t.span.start >= close.start {
                continue;
            }
            match t.kind {
                K::OpenParenToken => expected.push(K::CloseParenToken),
                K::OpenBraceToken => expected.push(K::CloseBraceToken),
                K::CloseParenToken | K::CloseBraceToken if expected.pop() != Some(t.kind) => {
                    return None;
                }
                _ => {}
            }
        }
        expected.is_empty().then_some(close)
    }

    fn rejected_target(&self, kind: ReferenceKind, name: Option<&str>) -> bool {
        let tree = self.tree;
        if tree.diagnostics.is_empty() {
            return false;
        }
        let Some(section) = self.define_section() else {
            return false;
        };
        // A broken initializer may absorb a later definition into trivia.
        // Do not invent a declaration, or treat the spelling as external.
        let section_end = tree.nodes[section.index()].full_span.end();
        if tree.skipped.iter().any(|&(_, run)| {
            if tree.nodes[run.index()].full_span.start > section_end {
                return false;
            }
            let parts = tree.children(run);
            parts.iter().enumerate().any(|(i, child)| {
                let Some(token) = child.token() else {
                    return false;
                };
                let keyword = tree.tokens[token.index()].kind;
                match (kind, keyword) {
                    (ReferenceKind::Function, K::FunctionKeyword)
                    | (ReferenceKind::Table, K::TableKeyword) => {
                        let next = parts
                            .get(i + 1)
                            .and_then(|c| c.token())
                            .map(|t| tree.tokens[t.index()]);
                        name.is_none_or(|s| {
                            next.is_none_or(|t| {
                                if !t.kind.is_identifier() {
                                    return true;
                                }
                                let text = t.value_text(self.source);
                                if kind == ReferenceKind::Table {
                                    text.to_lowercase() == s.to_lowercase()
                                } else {
                                    text.eq_ignore_ascii_case(s.split('.').next().unwrap_or(s))
                                }
                            })
                        })
                    }
                    (
                        ReferenceKind::Measure | ReferenceKind::Column,
                        K::MeasureKeyword | K::ColumnKeyword,
                    ) => true,
                    _ => false,
                }
            }) && self.enclosing_close(run).is_none()
        }) {
            return true;
        }
        tree.declarations(section).any(|id| {
            let relevant = match tree.nodes[id.index()].kind {
                N::FunctionDefinition => kind == ReferenceKind::Function,
                N::MeasureDefinition | N::ColumnDefinition => {
                    matches!(kind, ReferenceKind::Measure | ReferenceKind::Column)
                }
                N::TableDefinition => kind == ReferenceKind::Table,
                _ => false,
            };
            if !relevant {
                return false;
            }
            let Some(target) = tree.declaration(id).and_then(|d| d.name.node()) else {
                return true;
            };
            let node = tree.nodes[target.index()];
            node.contains_recovery
                || node.contains_diagnostics
                    && name.is_none_or(|s| {
                        tree.decoded_name(target, self.source)
                            .is_none_or(|text| text.to_lowercase() == s.to_lowercase())
                    })
        })
    }

    // A skipped or rejected declaration never enters the index. Its absence
    // does not prove a later spelling is external or belongs to an outer VAR.
    fn uncertain_name(&self, pos: u32, name: Option<&str>) -> bool {
        let tree = self.tree;
        if tree.diagnostics.is_empty() {
            return false;
        }
        let matches = |t: &dax_core::Token| {
            name.is_none_or(|s| t.value_text(self.source).eq_ignore_ascii_case(s))
        };
        for &owner in &tree.diagnostic_owners {
            let DiagnosticOwner::Token(token) = owner else {
                continue;
            };
            let Some(id) = tree.token_parent(token) else {
                continue;
            };
            let node = tree.nodes[id.index()];
            if !matches!(
                node.kind,
                N::VariableDeclaration | N::Parameter | N::QueryVariableDefinition
            ) || tree.declaration(id).and_then(|d| d.name.token()) != Some(token)
            {
                continue;
            }
            let t = &tree.tokens[token.index()];
            let block = tree.ancestors(id).find(|p| {
                matches!(
                    tree.nodes[p.index()].kind,
                    N::VariableExpression | N::LambdaExpression | N::QueryCompilationUnit
                )
            });
            if node.kind != N::QueryVariableDefinition
                && (pos < node.full_span.end()
                    || block.is_none_or(|p| pos > tree.nodes[p.index()].full_span.end()))
            {
                continue;
            }
            // The parser retains a rejected spelling before synthesizing
            // the zero-width declaration token at the same source gap.
            let spelling = tree.tokens[..=token.index()]
                .iter()
                .rev()
                .take_while(|v| v.span.start >= t.span.start)
                .find(|v| v.span.length != 0 && v.kind.is_identifier());
            if name.is_none() || spelling.is_none_or(matches) {
                return true;
            }
        }
        let define_end = self
            .define_section()
            .map(|id| tree.nodes[id.index()].full_span.end());
        tree.skipped.iter().any(|&(_, run)| {
            let span = tree.nodes[run.index()].full_span;
            // A later DEFINE VAR can bind an earlier initializer. Ordinary
            // VAR blocks remain sequential.
            if span.start > pos && define_end.is_none_or(|end| span.start > end) {
                return false;
            }
            let has_var = tree.children(run).windows(2).any(|pair| {
                pair[0]
                    .token()
                    .is_some_and(|t| tree.tokens[t.index()].kind == K::VarKeyword)
                    && pair[1]
                        .token()
                        .is_some_and(|t| matches(&tree.tokens[t.index()]))
            });
            if !has_var {
                return false;
            }
            // A real pair proves this is not a forward query declaration.
            if let Some(close) = self.enclosing_close(run)
                && (pos < span.start || pos >= close.end())
            {
                return false;
            }
            if let Some(parent) = tree.trivia_owner(run).and_then(|id| tree.token_parent(id))
                && let Some(block) = tree.ancestors_and_self(parent).find(|p| {
                    matches!(
                        tree.nodes[p.index()].kind,
                        N::VariableExpression | N::LambdaExpression | N::EvaluateStatement
                    )
                })
                && tree.nodes[block.index()].full_span.end() < pos
            {
                return false;
            }
            true
        })
    }

    fn skipped_result(&self, run: NodeId) -> Option<NodeId> {
        let tree = self.tree;
        let first = tree.children(run).first()?.token()?;
        if matches!(
            tree.tokens[first.index()].kind,
            K::CommaToken | K::CloseParenToken | K::CloseBraceToken
        ) {
            return None;
        }
        let start = tree.nodes[run.index()].full_span.start;
        tree.diagnostic_owners
            .iter()
            .enumerate()
            .find_map(|(i, owner)| {
                let DiagnosticOwner::Token(token) = *owner else {
                    return None;
                };
                let t = tree.tokens[token.index()];
                if t.span.start != start || t.kind != K::ReturnKeyword {
                    return None;
                }
                explain::result_gap(tree, i)
                    .filter(|gap| gap.skipped == run)
                    .map(|gap| gap.block)
            })
    }

    fn visible(&self, pos: u32) -> Fact<Vec<TextSpan>> {
        // Skipped text can extend beyond a synthetic RETURN and therefore
        // beyond its block. Only trust locals already active at the run.
        let skipped = self.tree.skipped.iter().map(|&(_, id)| id).find(|id| {
            let r = self.tree.nodes[id.index()].full_span;
            r.start <= pos && pos <= r.end()
        });
        let [left, right] = neighbors(self.tree, pos);
        // At a delimiter the gap can still extend the preceding result.
        // At RETURN or the next VAR it belongs to the newly active scope.
        let anchor = left.map_or(0, |t| self.tree.token_full_span(t).end());
        let missing_body = anchor <= pos
            && right.is_some_and(|t| self.tree.tokens[t.index()].span.start >= pos)
            && self.tree.diagnostic_owners.iter().any(|owner| {
                matches!(*owner, DiagnosticOwner::Node(id)
                    if self.tree.nodes[id.index()].kind == N::MissingExpression
                        && self.tree.nodes[id.index()].full_span.start == anchor)
            });
        let extend = missing_body
            || right.is_none_or(|t| {
                matches!(
                    self.tree.tokens[t.index()].kind,
                    K::CommaToken | K::CloseParenToken | K::CloseBraceToken
                )
            });
        let gap = if let Some(run) = skipped {
            self.tree.nodes[run.index()].full_span.start
        } else if extend {
            pos.min(anchor)
        } else {
            pos
        };
        let active = self.cache.visible_at(
            self.tree,
            self.source,
            gap,
            extend || skipped.is_some(),
            skipped.and_then(|run| self.skipped_result(run)),
        );
        let uncertain = self.uncertain_name(gap, None);
        let rejected_function = self.rejected_target(ReferenceKind::Function, None);
        let mut value = Vec::new();
        let mut ids = active.into_iter().peekable();
        let mut confidence = Confidence::Complete;
        for d in self.declarations() {
            if ids.peek() == Some(&d.id) {
                ids.next();
                let rejected = if d.kind == N::FunctionDefinition {
                    rejected_function
                        && self.rejected_target(ReferenceKind::Function, Some(&d.name))
                } else {
                    uncertain && self.uncertain_name(gap, Some(&d.name))
                };
                if self.established(d) && !rejected {
                    value.push(d.span)
                } else {
                    confidence = Confidence::Partial
                }
            }
        }
        if uncertain
            || rejected_function
            || skipped.is_some()
            || self.tree.nodes.iter().any(|n| {
                local(n.kind)
                    && n.contains_recovery
                    && n.full_span.start <= pos
                    && pos <= n.full_span.end()
            })
        {
            confidence = Confidence::Partial;
        }
        Fact { confidence, value }
    }

    pub fn definition(&self, pos: u32) -> Fact<Definition> {
        let contains = |s: TextSpan| {
            s.start <= pos && (pos < s.end() || pos == s.end() && pos as usize == self.source.len())
        };
        let decls = self.declarations();
        let mut result = Definition::Unknown;
        if let Some(d) = decls.iter().find(|d| contains(d.span)) {
            if self.established(d) {
                result = Definition::Local(d.span)
            }
        } else if let Some(r) = self
            .cache
            .occurrences(self.tree, self.source)
            .iter()
            .find(|r| contains(r.span))
        {
            result = if self.rejected_target(r.kind, Some(&r.name))
                || matches!(r.kind, ReferenceKind::Variable | ReferenceKind::Table)
                    && self.uncertain_name(r.span.start, Some(&r.name))
            {
                Definition::Unknown
            } else if r.ambiguous {
                Definition::Ambiguous
            } else if let Some(target) = r.target {
                decls
                    .iter()
                    .find(|d| d.id == target && self.established(d))
                    .map_or(Definition::Unknown, |d| Definition::Local(d.span))
            } else {
                Definition::External
            };
        }
        Fact {
            confidence: if result == Definition::Unknown {
                Confidence::Unavailable
            } else {
                Confidence::Complete
            },
            value: result,
        }
    }

    fn references(&self, pos: u32) -> Fact<Vec<TextSpan>> {
        let Definition::Local(span) = self.definition(pos).value else {
            return Fact {
                confidence: Confidence::Unavailable,
                value: vec![],
            };
        };
        let (ordinal, d) = self
            .declarations()
            .iter()
            .enumerate()
            .find(|(_, d)| d.span == span)
            .unwrap();
        let interval = self.cache.visibility(self.tree, self.source, ordinal);
        let in_scope = |p| {
            let contains = |s: TextSpan| s.start <= p && p <= s.end();
            interval.is_some_and(contains)
                && !self.declarations().iter().enumerate().any(|(i, shadow)| {
                    shadow.shadowed == Some(d.id)
                        && self.established(shadow)
                        && self
                            .cache
                            .visibility(self.tree, self.source, i)
                            .is_some_and(contains)
                })
        };
        let uses = self.cache.occurrences(self.tree, self.source);
        if d.kind == N::FunctionDefinition
            && self.rejected_target(ReferenceKind::Function, Some(&d.name))
        {
            return Fact {
                confidence: Confidence::Partial,
                value: Vec::new(),
            };
        }
        let mut confidence = Confidence::Complete;
        if interval.is_none()
            || uses.iter().any(|r| {
                r.ambiguous && in_scope(r.span.start) && r.name.eq_ignore_ascii_case(&d.name)
            })
            || self.tree.nodes.iter().any(|n| {
                matches!(
                    n.kind,
                    N::SkippedTokens | N::UnknownStatement | N::MissingExpression
                ) && in_scope(n.full_span.start)
            })
            || self.tree.tokens.iter().any(|t| {
                matches!(
                    t.state,
                    TokenState::Unterminated | TokenState::TerminalRecovery
                ) && in_scope(t.span.start)
            })
        {
            confidence = Confidence::Partial;
        }
        let mut value = Vec::new();
        for r in uses.iter().filter(|r| r.target == Some(d.id)) {
            if r.kind == ReferenceKind::Variable && self.uncertain_name(r.span.start, Some(&r.name))
            {
                confidence = Confidence::Partial;
            } else {
                value.push(r.span);
            }
        }
        Fact { confidence, value }
    }
}

impl Editor {
    fn scope<'a>(&'a mut self, doc: &'a Document, c: &Cursor) -> Result<Scope<'a>, DocumentError> {
        c.revision.check(doc)?;
        self.cursor(doc, c.byte)?;
        Ok(Scope {
            cache: &self.cache,
            tree: doc.arena(),
            source: doc.source(),
        })
    }
    pub fn visible(
        &mut self,
        doc: &Document,
        c: &Cursor,
    ) -> Result<Fact<Vec<TextSpan>>, DocumentError> {
        Ok(self.scope(doc, c)?.visible(c.byte))
    }
    pub fn definition(
        &mut self,
        doc: &Document,
        c: &Cursor,
    ) -> Result<Fact<Definition>, DocumentError> {
        Ok(self.scope(doc, c)?.definition(c.byte))
    }
    pub fn references(
        &mut self,
        doc: &Document,
        c: &Cursor,
    ) -> Result<Fact<Vec<TextSpan>>, DocumentError> {
        Ok(self.scope(doc, c)?.references(c.byte))
    }
}

#[cfg(feature = "_bindings")]
pub fn navigation(
    cache: &Cache,
    tree: &ParseArena,
    source: &str,
    pos: u32,
    question: u32,
    span: impl Fn(TextSpan) -> (u32, u32),
) -> Vec<u32> {
    let scope = Scope {
        cache,
        tree,
        source,
    };
    if question == 1 {
        let d = scope.definition(pos);
        let mut out = vec![d.confidence as u32];
        match d.value {
            Definition::Local(s) => {
                let (start, length) = span(s);
                out.extend([0, start, length]);
            }
            Definition::External => out.push(1),
            Definition::Ambiguous => out.push(2),
            Definition::Unknown => out.push(3),
        }
        return out;
    }
    let fact = if question == 0 {
        scope.visible(pos)
    } else {
        scope.references(pos)
    };
    let mut out = vec![fact.confidence as u32];
    for s in fact.value {
        let (start, length) = span(s);
        out.extend([start, length]);
    }
    out
}
