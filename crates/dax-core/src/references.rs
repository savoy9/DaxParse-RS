use crate::{
    NodeId, NodeKind as N, ParseArena, TextSpan, TokenKind as K, TokenState, Trivia, TriviaKind,
    arena::slice,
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
    /// The lexical VAR or lambda parameter declaration for a Variable use,
    /// unless simultaneous DEFINE declarations make the target ambiguous.
    /// Other kinds (including external `@` parameters) are not bound here.
    pub declaration: Option<NodeId>,
    pub name: Cow<'a, str>,
    pub qualifier: Option<Cow<'a, str>>,
}

#[derive(Clone, Copy)]
enum Visit {
    /// Unvisited range of `ParseArena::children`.
    Siblings(u32, u32),
    Bind(NodeId),
    Leave(usize),
    Finish,
}

#[derive(Default)]
struct Pending {
    inline: [Option<Visit>; 24],
    len: usize,
    spill: Vec<Visit>,
}

impl Pending {
    fn push(&mut self, visit: Visit) {
        if self.len < self.inline.len() {
            self.inline[self.len] = Some(visit);
            self.len += 1;
        } else {
            self.spill.push(visit);
        }
    }

    fn pop(&mut self) -> Option<Visit> {
        if let Some(visit) = self.spill.pop() {
            return Some(visit);
        }
        self.len = self.len.checked_sub(1)?;
        self.inline[self.len]
    }

    // Keep one continuation per level, not one entry per child of a wide list.
    fn descend(&mut self, tree: &ParseArena, start: usize, end: usize) -> Option<NodeId> {
        let mut rest = tree.children[start..end].iter();
        let first = rest.find_map(|c| c.node())?;
        if rest.len() > 1 || rest.as_slice().first().is_some_and(|c| c.node().is_some()) {
            self.push(Visit::Siblings((end - rest.len()) as u32, end as u32));
        }
        Some(first)
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Local {
    pub(crate) declaration: Option<NodeId>,
}

#[derive(Default)]
pub(crate) struct Scope {
    inline: [(TextSpan, Local); 16],
    pub(crate) len: usize,
    // Index only overflow entries so large DEFINE lists don't turn quadratic.
    spill: Vec<Binding>,
    heads: Vec<usize>,
}

struct Binding {
    name: TextSpan,
    local: Local,
    hash: usize,
    previous: usize,
}

impl Scope {
    fn hash(name: &str) -> usize {
        name.bytes().fold(0usize, |h, b| {
            h.wrapping_mul(16777619) ^ b.to_ascii_lowercase() as usize
        })
    }

    pub(crate) fn bind_query(&mut self, name: TextSpan, source: &str, id: NodeId) {
        let unique = self.lookup(name.text(source), source).is_none();
        self.bind(name, source, unique.then_some(id));
    }

    pub(crate) fn bind(&mut self, name: TextSpan, source: &str, declaration: Option<NodeId>) {
        let local = Local { declaration };
        if self.len < self.inline.len() {
            self.inline[self.len] = (name, local);
        } else {
            if self.spill.len() == self.heads.len() {
                self.heads.resize((2 * self.heads.len()).max(32), 0);
                self.heads.fill(0);
                let mask = self.heads.len() - 1;
                for (i, entry) in self.spill.iter_mut().enumerate() {
                    entry.previous = core::mem::replace(&mut self.heads[entry.hash & mask], i + 1);
                }
            }
            let hash = Self::hash(name.text(source));
            let bucket = hash & (self.heads.len() - 1);
            let previous = core::mem::replace(&mut self.heads[bucket], self.spill.len() + 1);
            self.spill.push(Binding {
                name,
                local,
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

    pub(crate) fn lookup(&self, name: &str, source: &str) -> Option<Local> {
        if self.len == 0 {
            return None;
        }
        let matches = |key: TextSpan| {
            key.length as usize == name.len() && key.text(source).eq_ignore_ascii_case(name)
        };
        if !self.spill.is_empty() {
            let hash = Self::hash(name);
            let mut link = self.heads[hash & (self.heads.len() - 1)];
            while link != 0 {
                let entry = &self.spill[link - 1];
                if entry.hash == hash && matches(entry.name) {
                    return Some(entry.local);
                }
                link = entry.previous;
            }
        }
        self.inline[..self.len.min(self.inline.len())]
            .iter()
            .rev()
            .find_map(|&(key, local)| matches(key).then_some(local))
    }
}

/// Resumable traversal shared by the borrowing iterators and by adapters that
/// cannot hold Rust borrows between calls. As with arena IDs, always supply the
/// same tree and source.
pub struct ReferenceCursor {
    next: Option<NodeId>,
    /// Bind declarations but report nothing until this node is entered.
    target: Option<NodeId>,
    pending: Pending,
    scope: Scope,
}

impl ReferenceCursor {
    /// At the last yielded use, would a standalone table spelling bind locally?
    #[cfg(feature = "_bindings")]
    pub fn captures(&self, name: &str, source: &str) -> bool {
        self.scope.lookup(name, source).is_some()
    }

    /// Only declarations within `root` participate in binding.
    fn from_root(root: Option<NodeId>) -> Self {
        Self {
            next: root,
            target: None,
            pending: Pending::default(),
            scope: Scope::default(),
        }
    }

    /// Uses under `target`, or the use containing it, bound in the whole tree.
    pub fn new(tree: &ParseArena, mut target: NodeId, ancestors: bool) -> Self {
        // Only a qualified or dotted name can be both a use and an ancestor.
        // Its parts are never uses. Avoid walking back up the ancestry per hit.
        if ancestors {
            match tree.nodes[target.index()].parent {
                Some(parent)
                    if matches!(
                        tree.nodes[parent.index()].kind,
                        N::QualifiedName | N::DottedName
                    ) =>
                {
                    target = parent
                }
                _ => return Self::from_root(None),
            }
        }
        Self {
            target: Some(target),
            ..Self::from_root(tree.root())
        }
    }

    // Without inlining, native borrowed walks keep their state in memory and
    // run about 15% slower. Each call site compiles its own copy.
    #[inline(always)]
    pub fn advance<'src>(
        &mut self,
        tree: &ParseArena,
        source: &'src str,
    ) -> Option<Reference<'src>> {
        self.advance_with::<false>(tree, source, |_, _, _| {})
    }

    // Expose the same activation events to the optional scope index. The
    // ordinary cursor doesn't compute shadowing or visibility intervals.
    #[inline(always)]
    pub fn advance_with<'src, const TRACE: bool>(
        &mut self,
        tree: &ParseArena,
        source: &'src str,
        mut activated: impl FnMut(NodeId, Option<NodeId>, TextSpan),
    ) -> Option<Reference<'src>> {
        let mut next = self.next.take();
        loop {
            let Some(node) = next.take() else {
                match self.pending.pop()? {
                    Visit::Siblings(start, end) => {
                        next = self.pending.descend(tree, start as usize, end as usize)
                    }
                    Visit::Bind(id) => {
                        let name = tree.declaration(id).unwrap().name.token().unwrap();
                        let t = tree.tokens[name.index()];
                        if t.state != TokenState::Missing {
                            if TRACE {
                                let declaration = tree.nodes[id.index()];
                                let mut block = tree.nodes[declaration.parent.unwrap().index()];
                                if declaration.kind == N::Parameter {
                                    block = tree.nodes[block.parent.unwrap().index()];
                                }
                                activated(
                                    id,
                                    self.scope
                                        .lookup(t.span.text(source), source)
                                        .and_then(|l| l.declaration),
                                    TextSpan::bounds(
                                        declaration.full_span.end(),
                                        block.full_span.end(),
                                    ),
                                );
                            }
                            self.scope.bind(t.span, source, Some(id));
                        }
                    }
                    Visit::Leave(len) => self.scope.truncate(len),
                    Visit::Finish => {
                        self.pending.len = 0;
                        self.pending.spill.clear();
                    }
                }
                continue;
            };
            if self.target == Some(node) {
                self.target = None;
                self.pending.push(Visit::Finish);
            }
            let children = tree.child_range(node);
            let mut start = children.start;
            match tree.nodes[node.index()].kind {
                N::VariationExpression => {
                    // Only the base column is a reference, not the variation name.
                    next = tree.variation(node).map(|(base, _)| base);
                    continue;
                }
                N::VariableExpression | N::LambdaExpression => {
                    self.pending.push(Visit::Leave(self.scope.len))
                }
                N::DefineSection => {
                    // Query VARs form one simultaneous group, unlike a RETURN block.
                    let vars = tree.children(node).iter().filter_map(|c| {
                        let id = c.node()?;
                        if tree.nodes[id.index()].kind != N::QueryVariableDefinition {
                            return None;
                        }
                        let name = tree.children(id)[1].token()?;
                        let t = tree.tokens[name.index()];
                        (t.state != TokenState::Missing).then_some((id, t.span))
                    });
                    for (id, span) in vars.clone() {
                        self.scope.bind_query(span, source, id);
                    }
                    if TRACE {
                        for (id, span) in vars {
                            if self
                                .scope
                                .lookup(span.text(source), source)
                                .is_some_and(|l| l.declaration == Some(id))
                            {
                                activated(
                                    id,
                                    None,
                                    tree.nodes[tree.root().unwrap().index()].full_span,
                                );
                            }
                        }
                    }
                }
                N::VariableDeclaration | N::Parameter => {
                    self.pending.push(Visit::Bind(node));
                }
                N::MeasureDefinition
                | N::ColumnDefinition
                | N::TableDefinition
                | N::FunctionDefinition
                | N::MParameterDefinition
                | N::EntityDefinition
                | N::VisualAxisClause => start += 2,
                N::FormulaDefinitionCompilationUnit => {
                    if let Some(i) = tree.children(node).iter().position(|c| {
                        c.token()
                            .is_some_and(|t| tree.tokens[t.index()].kind == K::EqualsToken)
                    }) {
                        start += i + 1;
                    }
                }
                N::QualifiedName
                | N::QuotedName
                | N::BracketedName
                | N::IdentifierName
                | N::DottedName => {
                    if self.target.is_none()
                        && let Some(reference) = tree.name_reference(node, source, &self.scope)
                    {
                        return Some(reference);
                    }
                    continue;
                }
                _ => {}
            }
            next = self.pending.descend(tree, start, children.end);
        }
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
            result.push_str(slice(source, cursor..t.span.start as usize));
            cursor = t.span.end() as usize;
        }
        if cursor != 0 {
            result.push_str(slice(source, cursor..));
        }
        cursor != 0
    }

    /// Expression references in source order, excluding definition names,
    /// declarations and skipped tokens. Ordinary VARs become visible after their
    /// initializer; DEFINE variables are visible throughout the query.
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
        root: Option<NodeId>,
        source: &'src str,
    ) -> impl Iterator<Item = Reference<'src>> + 'tree {
        let mut cursor = ReferenceCursor::from_root(root);
        iter::from_fn(move || cursor.advance(self, source))
    }

    fn name_reference<'a>(
        &self,
        node: NodeId,
        source: &'a str,
        scope: &Scope,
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
                N::IdentifierName | N::QuotedName => {
                    if let Some(local) = scope.lookup(&name, source) {
                        declaration = local.declaration;
                        Variable
                    } else {
                        Table
                    }
                }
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
