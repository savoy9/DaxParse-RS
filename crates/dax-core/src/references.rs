use crate::{
    NodeId, NodeKind as N, ParseArena, TaggedChild, TokenKind as K, TokenState, Trivia, TriviaKind,
};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::iter;

/// Syntactic categories, not model binding. `T[X]` is a column candidate
/// and `[X]` a measure candidate; a semantic model can override either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceKind {
    Table,
    Column,
    Measure,
    Function,
    Variable,
    Parameter,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reference<'a> {
    pub kind: ReferenceKind,
    /// The name node, including the qualifier for `T[X]`, excluding call arguments.
    pub node: NodeId,
    /// The lexical VAR or lambda parameter declaration for a Variable use.
    /// Other kinds (including external `@` parameters) are not bound here.
    pub declaration: Option<NodeId>,
    pub name: Cow<'a, str>,
    pub qualifier: Option<Cow<'a, str>>,
}

#[derive(Clone, Copy)]
enum Visit<'a> {
    Siblings(&'a [TaggedChild]),
    Bind(NodeId),
    Leave(usize),
}

#[derive(Default)]
struct Pending<'a> {
    inline: [Option<Visit<'a>>; 24],
    len: usize,
    spill: Vec<Visit<'a>>,
}

impl<'a> Pending<'a> {
    fn push(&mut self, visit: Visit<'a>) {
        if self.len < self.inline.len() {
            self.inline[self.len] = Some(visit);
            self.len += 1;
        } else {
            self.spill.push(visit);
        }
    }

    fn pop(&mut self) -> Option<Visit<'a>> {
        if let Some(visit) = self.spill.pop() {
            return Some(visit);
        }
        self.len = self.len.checked_sub(1)?;
        self.inline[self.len]
    }

    // Keep one continuation per level, not one entry per child of a wide list.
    fn descend(&mut self, children: &'a [TaggedChild]) -> Option<NodeId> {
        let mut rest = children.iter();
        let first = rest.find_map(|c| c.node())?;
        if rest.len() > 1 || rest.as_slice().first().is_some_and(|c| c.node().is_some()) {
            self.push(Visit::Siblings(rest.as_slice()));
        }
        Some(first)
    }
}

#[derive(Default)]
pub(crate) struct Scope<Key> {
    inline: [Option<(Key, NodeId)>; 16],
    pub(crate) len: usize,
    // Index only overflow entries so large DEFINE lists don't turn quadratic.
    spill: Vec<Binding<Key>>,
    heads: Vec<usize>,
}

struct Binding<Key> {
    name: Key,
    id: NodeId,
    hash: usize,
    previous: usize,
}

impl<Key: Copy> Scope<Key> {
    fn hash(name: &str) -> usize {
        name.bytes().fold(0usize, |h, b| {
            h.wrapping_mul(16777619) ^ b.to_ascii_lowercase() as usize
        })
    }

    pub(crate) fn bind(&mut self, name: Key, text: &str, id: NodeId) {
        if self.len < self.inline.len() {
            self.inline[self.len] = Some((name, id));
        } else {
            if self.spill.len() == self.heads.len() {
                self.heads.resize((2 * self.heads.len()).max(32), 0);
                self.heads.fill(0);
                let mask = self.heads.len() - 1;
                for (i, entry) in self.spill.iter_mut().enumerate() {
                    entry.previous = core::mem::replace(&mut self.heads[entry.hash & mask], i + 1);
                }
            }
            let hash = Self::hash(text);
            let bucket = hash & (self.heads.len() - 1);
            let previous = core::mem::replace(&mut self.heads[bucket], self.spill.len() + 1);
            self.spill.push(Binding {
                name,
                id,
                hash,
                previous,
            });
        }
        self.len += 1;
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        while self.spill.len() > len.saturating_sub(self.inline.len()) {
            let entry = self.spill.pop().unwrap();
            let bucket = entry.hash & (self.heads.len() - 1);
            self.heads[bucket] = entry.previous;
        }
        self.len = len;
    }

    pub(crate) fn lookup<'a>(&self, name: &str, text: impl Fn(Key) -> &'a str) -> Option<NodeId> {
        if self.len == 0 {
            return None;
        }
        if !self.spill.is_empty() {
            let hash = Self::hash(name);
            let mut link = self.heads[hash & (self.heads.len() - 1)];
            while link != 0 {
                let entry = &self.spill[link - 1];
                if entry.hash == hash && text(entry.name).eq_ignore_ascii_case(name) {
                    return Some(entry.id);
                }
                link = entry.previous;
            }
        }
        self.inline[..self.len.min(self.inline.len())]
            .iter()
            .rev()
            .find_map(|entry| {
                let (key, id) = (*entry)?;
                text(key).eq_ignore_ascii_case(name).then_some(id)
            })
    }
}

impl ParseArena {
    /// Leading comments plus directives after an introducer, even when
    /// lexer ownership puts them on the previous token. Never cross skipped code.
    pub fn preceding_comments(&self, node: NodeId, source: &str) -> impl Iterator<Item = &Trivia> {
        let span = self.nodes[node.index()].full_span;
        let first = self.find_token(node, span.start, false);
        let leading = first.map_or(&[][..], |t| self.trivia(t).0);
        let mut previous = &[][..];
        if !leading
            .first()
            .is_some_and(|c| c.kind == TriviaKind::SkippedTokensTrivia)
            && let Some(prev) = first.and_then(|t| self.prev_token(t, false))
        {
            let tail = self.trivia(prev).1;
            if matches!(
                self.tokens[prev.index()].kind,
                K::CommaToken
                    | K::EqualsToken
                    | K::OpenParenToken
                    | K::OpenBraceToken
                    | K::LambdaArrowToken
                    | K::DefineKeyword
                    | K::EvaluateKeyword
                    | K::ReturnKeyword
            ) || (matches!(
                self.nodes[node.index()].kind,
                N::VariableDeclaration | N::QueryVariableDefinition
            ) && !tail
                .iter()
                .any(|t| t.span.text(source).contains(crate::lexer::eol)))
            {
                previous = tail;
            }
        }
        previous
            .iter()
            .chain(leading)
            .filter(|t| t.kind.is_comment_trivia())
    }

    /// Remove only comment trivia. Does not normalize whitespace or insert
    /// token separators. The original text is borrowed when there are no comments.
    pub fn without_comments<'a>(&self, source: &'a str) -> Cow<'a, str> {
        let mut result = String::new();
        if self.write_without_comments(source, &mut result) {
            Cow::Owned(result)
        } else {
            Cow::Borrowed(source)
        }
    }

    /// Reuse output storage and fail before writing if a lexer limit hid trivia.
    pub fn strip_comments_into(
        &self,
        source: &str,
        out: &mut String,
    ) -> Result<(), crate::DiagCode> {
        use crate::DiagCode::{CandidateLengthExceeded, ElementCountExceeded};
        if let Some(d) = self
            .diagnostics()
            .find(|d| matches!(d.code, CandidateLengthExceeded | ElementCountExceeded))
        {
            return Err(d.code);
        }
        out.clear();
        if !self.write_without_comments(source, out) {
            out.push_str(source);
        }
        Ok(())
    }

    fn write_without_comments(&self, source: &str, result: &mut String) -> bool {
        let mut cursor = 0;
        for t in self.trivia.iter().filter(|t| t.kind.is_comment_trivia()) {
            result.push_str(&source[cursor..t.span.start as usize]);
            cursor = t.span.end() as usize;
        }
        if cursor != 0 {
            result.push_str(&source[cursor..]);
        }
        cursor != 0
    }

    /// Expression references in source order, excluding definition names,
    /// declarations and skipped tokens. VARs become visible after their initializer.
    pub fn references<'tree, 'src: 'tree>(
        &'tree self,
        source: &'src str,
    ) -> impl Iterator<Item = Reference<'src>> + 'tree {
        self.references_from(self.root(), source)
    }

    /// Replace `out` with references under `root`, reusing its capacity.
    /// Only declarations within this subtree participate in binding.
    pub fn references_into<'src>(
        &self,
        root: NodeId,
        source: &'src str,
        out: &mut Vec<Reference<'src>>,
    ) {
        out.clear();
        out.extend(self.references_from(Some(root), source));
    }

    fn references_from<'tree, 'src: 'tree>(
        &'tree self,
        mut next: Option<NodeId>,
        source: &'src str,
    ) -> impl Iterator<Item = Reference<'src>> + 'tree {
        let mut pending = Pending::default();
        let mut scope = Scope::default();
        iter::from_fn(move || {
            loop {
                let Some(node) = next.take() else {
                    match pending.pop()? {
                        Visit::Siblings(rest) => next = pending.descend(rest),
                        Visit::Bind(id) => {
                            let name = self.declaration(id).unwrap().name.token().unwrap();
                            let t = self.tokens[name.index()];
                            if t.state != TokenState::Missing {
                                let name = t.span.text(source);
                                scope.bind(name, name, id);
                            }
                        }
                        Visit::Leave(len) => scope.truncate(len),
                    }
                    continue;
                };
                let kind = self.nodes[node.index()].kind;
                let mut skip = 0;
                match kind {
                    N::VariationExpression => {
                        // Only the base column is a reference, not the variation name.
                        next = self.variation(node).map(|(base, _)| base);
                        continue;
                    }
                    N::VariableExpression | N::LambdaExpression => {
                        pending.push(Visit::Leave(scope.len))
                    }
                    N::VariableDeclaration | N::QueryVariableDefinition | N::Parameter => {
                        pending.push(Visit::Bind(node));
                    }
                    N::MeasureDefinition
                    | N::ColumnDefinition
                    | N::TableDefinition
                    | N::FunctionDefinition
                    | N::MParameterDefinition
                    | N::EntityDefinition
                    | N::VisualAxisClause => skip = 2,
                    N::FormulaDefinitionCompilationUnit => {
                        if let Some(i) = self.children(node).iter().position(|c| {
                            c.token()
                                .is_some_and(|t| self.tokens[t.index()].kind == K::EqualsToken)
                        }) {
                            skip = i + 1;
                        }
                    }
                    N::QualifiedName
                    | N::QuotedName
                    | N::BracketedName
                    | N::IdentifierName
                    | N::DottedName => {
                        if let Some(reference) =
                            self.name_reference(node, source, |name| scope.lookup(name, |s| s))
                        {
                            return Some(reference);
                        }
                        continue;
                    }
                    _ => {}
                }
                next = pending.descend(&self.children(node)[skip..]);
            }
        })
    }

    pub(crate) fn name_reference<'a>(
        &self,
        node: NodeId,
        source: &'a str,
        lookup: impl FnOnce(&str) -> Option<NodeId>,
    ) -> Option<Reference<'a>> {
        use ReferenceKind::*;
        let value = |n| {
            let t = self.tokens[self.children(n).first()?.token()?.index()];
            (t.state != TokenState::Missing).then(|| t.value_text(source))
        };
        let n = self.nodes[node.index()];
        let parent = n.parent?;
        let parent_kind = self.nodes[parent.index()].kind;
        let mut qualifier = None;
        let name = match n.kind {
            N::QualifiedName => {
                let (table, member) = self.qualified_name(node)?;
                qualifier = Some(value(table)?);
                value(member)?
            }
            N::DottedName => {
                let mut joined = String::new();
                for part in self.children(node).iter().filter_map(|c| c.node()) {
                    if !joined.is_empty() {
                        joined.push('.');
                    }
                    joined.push_str(&value(part)?);
                }
                Cow::Owned(joined)
            }
            _ => value(node)?,
        };
        let mut declaration = None;
        let kind = if parent_kind == N::CallExpression {
            Function
        } else if parent_kind == N::PrefixUnaryExpression
            && self.tokens[self.children(parent)[0].token()?.index()].kind == K::AtToken
        {
            Parameter
        } else {
            match n.kind {
                N::QualifiedName => Column,
                N::BracketedName => Measure,
                N::IdentifierName => {
                    declaration = lookup(&name);
                    if declaration.is_some() {
                        Variable
                    } else {
                        Table
                    }
                }
                N::QuotedName => Table,
                _ => return None,
            }
        };
        Some(Reference {
            kind,
            node,
            declaration,
            name,
            qualifier,
        })
    }
}
