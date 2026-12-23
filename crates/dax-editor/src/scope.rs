use super::*;
use dax_analysis::Declaration;
use dax_core::{NodeId, ReferenceKind};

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

    fn visible(&self, pos: u32) -> Fact<Vec<TextSpan>> {
        // Skipped text can extend beyond a synthetic RETURN and therefore
        // beyond its block. Only trust locals already active at the run.
        let skipped = self
            .tree
            .skipped
            .iter()
            .map(|(_, id)| self.tree.nodes[id.index()].full_span)
            .find(|r| r.start <= pos && pos <= r.end());
        let active = self.cache.visible_at(
            self.tree,
            self.source,
            skipped.map_or(pos, |r| r.start),
            skipped.is_some() || pos as usize == self.source.len(),
        );
        let mut value = Vec::new();
        let mut ids = active.into_iter().peekable();
        let mut confidence = Confidence::Complete;
        for d in self.declarations() {
            if ids.peek() == Some(&d.id) {
                ids.next();
                if self.established(d) {
                    value.push(d.span)
                } else {
                    confidence = Confidence::Partial
                }
            }
        }
        if skipped.is_some()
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
            result = if r.ambiguous {
                Definition::Ambiguous
            } else if let Some(target) = r.target {
                decls
                    .iter()
                    .find(|d| d.id == target && self.established(d))
                    .map_or(Definition::Unknown, |d| Definition::Local(d.span))
            } else if matches!(r.kind, ReferenceKind::Function | ReferenceKind::Table)
                && self
                    .tree
                    .nodes
                    .iter()
                    .any(|n| n.kind == N::DefineSection && n.contains_recovery)
            {
                Definition::Unknown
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
        let d = self.declarations().iter().find(|d| d.span == span).unwrap();
        let uses = self.cache.occurrences(self.tree, self.source);
        let mut confidence = Confidence::Complete;
        if uses
            .iter()
            .any(|r| r.ambiguous && r.name.eq_ignore_ascii_case(&d.name))
            || self.tree.nodes.iter().any(|n| {
                matches!(
                    n.kind,
                    N::SkippedTokens | N::UnknownStatement | N::MissingExpression
                )
            })
            || self.tree.tokens.iter().any(|t| {
                matches!(
                    t.state,
                    TokenState::Unterminated | TokenState::TerminalRecovery
                )
            })
        {
            confidence = Confidence::Partial;
        }
        Fact {
            confidence,
            value: uses
                .iter()
                .filter(|r| r.target == Some(d.id))
                .map(|r| r.span)
                .collect(),
        }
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
