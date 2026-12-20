use crate::{NodeId, NodeKind as N, ParseArena, TokenKind as K, TokenState, Trivia, TriviaKind};
use alloc::{borrow::Cow, collections::BTreeMap, string::String, vec::Vec};
use core::{cmp::Ordering, iter};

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

enum Visit {
    Node(NodeId),
    Bind(NodeId),
    Leave(usize),
}

// DAX binding names are ASCII. Compare borrowed slices without allocating a
// normalized copy for every lookup or scanning every visible declaration.
#[derive(Clone, Copy, Eq)]
struct Binding<'a>(&'a str);

impl PartialEq for Binding<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Ord for Binding<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let lower = |b: u8| b.to_ascii_lowercase();
        self.0.bytes().map(lower).cmp(other.0.bytes().map(lower))
    }
}

impl PartialOrd for Binding<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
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
        let mut pending: Vec<_> = self.root().map(Visit::Node).into_iter().collect();
        let mut bindings = BTreeMap::new();
        let mut introduced = Vec::new();
        iter::from_fn(move || {
            loop {
                let node = match pending.pop()? {
                    Visit::Node(id) => id,
                    Visit::Bind(id) => {
                        let name = self.declaration(id).unwrap().name.token().unwrap();
                        let t = self.tokens[name.index()];
                        if t.state != TokenState::Missing {
                            let key = Binding(t.span.text(source));
                            introduced.push((key, bindings.insert(key, id)));
                        }
                        continue;
                    }
                    Visit::Leave(len) => {
                        // Unwind in reverse even for repeated names in one scope.
                        for (key, previous) in introduced.drain(len..).rev() {
                            if let Some(outer) = previous {
                                bindings.insert(key, outer);
                            } else {
                                bindings.remove(&key);
                            }
                        }
                        continue;
                    }
                };
                let children = self.children(node);
                let kind = self.nodes[node.index()].kind;
                let mut skip = 0;
                match kind {
                    N::VariableExpression | N::LambdaExpression => {
                        pending.push(Visit::Leave(introduced.len()))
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
                        if let Some(i) = children.iter().position(|c| {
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
                        if let Some(reference) = self.name_reference(node, source, &bindings) {
                            return Some(reference);
                        }
                        continue;
                    }
                    _ => {}
                }
                pending.extend(
                    children[skip..]
                        .iter()
                        .rev()
                        .filter_map(|c| c.node().map(Visit::Node)),
                );
            }
        })
    }

    fn name_reference<'a>(
        &self,
        node: NodeId,
        source: &'a str,
        bindings: &BTreeMap<Binding<'_>, NodeId>,
    ) -> Option<Reference<'a>> {
        use ReferenceKind::*;
        let value = |n| {
            let t = self.tokens[self.children(n).first()?.token()?.index()];
            (t.state != TokenState::Missing).then(|| t.value_text(source))
        };
        let n = self.nodes[node.index()];
        let parent = n.parent?;
        let parent_kind = self.nodes[parent.index()].kind;
        let children = self.children(node);
        let mut qualifier = None;
        let name = match n.kind {
            N::QualifiedName => {
                let (table, member) = self.qualified_name(node)?;
                qualifier = Some(value(table)?);
                value(member)?
            }
            N::DottedName => {
                let mut joined = String::new();
                for part in children.iter().filter_map(|c| c.node()) {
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
                    declaration = bindings.get(&Binding(&name)).copied();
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
