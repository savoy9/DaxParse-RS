use super::*;
use crate::{Reference, ReferenceKind, references::Scope};
use alloc::{borrow::Cow, string::String};

/// Whole-source reference extraction. Keeps the lexer buffer,
/// not the CST. IDs are the ordinals a matching `parse_into` would produce;
/// the diagnostics arena itself cannot be navigated.
#[derive(Default)]
pub struct ReducedReferences {
    scope: Scope,
    query_vars: Vec<(TextSpan, NodeId)>,
    levels: Vec<usize>,
    pub(super) names: Vec<Option<TextSpan>>,
    pub(super) skipping: bool,
    nodes: u32,
    records: Vec<Record>,
    decoded: String,
}

struct Record {
    kind: ReferenceKind,
    node: NodeId,
    declaration: Option<NodeId>,
    span: TextSpan,
    name: Value,
    qualifier: Option<Value>,
}

enum Value {
    Source(TextSpan),
    Decoded(TextSpan),
}

impl ReducedReferences {
    /// Returns each reference with its trimmed byte span, including any
    /// qualifier. Names borrow the input or this reusable decode buffer.
    pub fn extract<'a>(
        &'a mut self,
        source: &'a str,
        options: ParseOptions,
        diagnostics: &mut ParseArena,
    ) -> impl ExactSizeIterator<Item = (Reference<'a>, TextSpan)> + 'a {
        self.scope.truncate(0);
        self.nodes = 0;
        self.records.clear();
        self.decoded.clear();
        crate::lexer::lex_for_parse(source, LexOptions::default(), diagnostics, false);
        run::<false, true>(source, options, diagnostics, Some(self), ());
        debug_assert!(self.names.is_empty() && self.levels.is_empty() && !self.skipping);
        let decoded = self.decoded.as_str();
        let text = move |value: &Value| {
            Cow::Borrowed(match value {
                Value::Source(span) => span.text(source),
                Value::Decoded(span) => span.text(decoded),
            })
        };
        self.records.iter().map(move |r| {
            (
                Reference {
                    kind: r.kind,
                    node: r.node,
                    declaration: r.declaration,
                    name: text(&r.name),
                    qualifier: r.qualifier.as_ref().map(text),
                },
                r.span,
            )
        })
    }

    pub(super) fn enter(&mut self) {
        self.levels.push(self.scope.len);
    }

    pub(super) fn reduce(&mut self, source: &str, kind: N) {
        self.nodes += 1;
        match kind {
            N::QueryVariableDefinition => {
                if let Some(span) = self.names.pop().unwrap() {
                    self.query_vars
                        .push((span, NodeId::new(self.nodes - 1).unwrap()));
                }
            }
            N::VariableDeclaration | N::Parameter => {
                if let Some(span) = self.names.pop().unwrap() {
                    self.scope
                        .bind(span, source, Some(NodeId::new(self.nodes - 1).unwrap()));
                }
            }
            N::LambdaExpression | N::VariableExpression => {
                self.scope.truncate(self.levels.pop().unwrap())
            }
            N::DefineSection if !self.query_vars.is_empty() => {
                // Bind the whole group at once, after nested blocks have
                // resolved their own uses. This also handles repeated names.
                for (span, id) in self.query_vars.drain(..) {
                    self.scope.bind_query(span, source, id);
                }
                for r in &mut self.records {
                    if r.kind == ReferenceKind::Table {
                        let name = match r.name {
                            Value::Source(span) => span.text(source),
                            Value::Decoded(span) => span.text(&self.decoded),
                        };
                        if let Some(local) = self.scope.lookup(name, source) {
                            r.declaration = local.declaration;
                            r.kind = ReferenceKind::Variable;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn value(&mut self, source: &str, token: Token) -> Value {
        let start = self.decoded.len() as u32;
        if let Some(span) = token.borrow_or_append(source, &mut self.decoded) {
            Value::Source(span)
        } else {
            Value::Decoded(TextSpan::bounds(start, self.decoded.len() as u32))
        }
    }
}

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    pub(super) fn emit_name(&mut self, first: usize, kind: N, mut category: ReferenceKind) {
        let out = self.refs.as_mut().unwrap();
        let tokens = &self.tree.tokens[first..self.index];
        let head = tokens[0];
        let mut declaration = None;
        let mut qualifier = None;
        let name = match kind {
            N::DottedName => {
                // Missing name segments have no lexical token and suppress the reference.
                let start = out.decoded.len();
                for (i, token) in tokens.iter().enumerate() {
                    if (token.kind == K::DotToken) != (i % 2 == 1)
                        || (i + 1 == tokens.len() && i % 2 == 1)
                    {
                        out.decoded.truncate(start);
                        return;
                    }
                    out.decoded.push_str(token.span.text(self.source));
                }
                Value::Decoded(TextSpan::bounds(start as u32, out.decoded.len() as u32))
            }
            N::QualifiedName => {
                qualifier = Some(out.value(self.source, head));
                out.value(self.source, tokens[1])
            }
            N::IdentifierName | N::QuotedName => {
                let value = if kind == N::IdentifierName {
                    Value::Source(head.span)
                } else {
                    out.value(self.source, head)
                };
                if category == ReferenceKind::Table && out.scope.len != 0 {
                    let name = match value {
                        Value::Source(span) => span.text(self.source),
                        Value::Decoded(span) => span.text(&out.decoded),
                    };
                    if let Some(local) = out.scope.lookup(name, self.source) {
                        declaration = local.declaration;
                        category = ReferenceKind::Variable;
                    }
                }
                value
            }
            _ => out.value(self.source, head),
        };
        out.records.push(Record {
            kind: category,
            node: NodeId::new(out.nodes - 1).unwrap(),
            declaration,
            name,
            qualifier,
            span: TextSpan::bounds(head.span.start, self.last_end.unwrap()),
        });
    }
}
