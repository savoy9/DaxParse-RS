use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct ReferenceRecord {
    pub kind: ReferenceKind,
    pub name: String,
    pub qualifier: Option<String>,
    pub span: TextSpan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    Present,
    Omitted,
    Missing,
    Recovered,
}

#[derive(Clone, Copy, Debug)]
pub struct Separated<'a, T> {
    pub(super) list: NodeView<'a>,
    pub(super) cast: fn(NodeView<'a>) -> T,
}

impl<'a, T> Separated<'a, T> {
    pub fn len(&self) -> usize {
        (self.list.width() - 1) / 2
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn get(&self, index: usize) -> Option<T> {
        (index < self.len()).then(|| (self.cast)(self.list.node(1 + index * 2)))
    }
}

impl<'a, T: 'a> Separated<'a, T> {
    pub fn iter(self) -> impl ExactSizeIterator<Item = T> + 'a {
        (0..self.len()).map(move |i| self.get(i).unwrap())
    }
}

impl<'a> Argument<'a> {
    pub fn expression(self) -> Option<NodeView<'a>> {
        (self.kind() != NodeKind::OmittedArgument).then(|| self.node(0))
    }
    pub fn state(self) -> SlotState {
        argument_state(self.doc.arena(), self.id).unwrap()
    }
}

pub fn argument_state(tree: &ParseArena, id: NodeId) -> Option<SlotState> {
    let arg = tree.nodes[id.index()];
    match arg.kind {
        NodeKind::OmittedArgument => return Some(SlotState::Omitted),
        NodeKind::Argument => {}
        _ => return None,
    }
    let expr = tree.expression(id)?;
    if tree.nodes[expr.index()].kind == NodeKind::MissingExpression {
        return Some(SlotState::Missing);
    }
    // Recovery after an expression belongs to the following comma or closer.
    let skipped = || {
        !tree.skipped.is_empty()
            && arg.full_span.length != 0
            && tree
                .next_token(tree.edge_token(id, false), true)
                .is_some_and(|t| {
                    tree.token_parent(t) == arg.parent
                        && tree
                            .trivia(t)
                            .0
                            .iter()
                            .any(|v| v.kind == TriviaKind::SkippedTokensTrivia)
                })
    };
    Some(if arg.contains_recovery || skipped() {
        SlotState::Recovered
    } else {
        SlotState::Present
    })
}

impl Named for Call<'_> {
    fn name(&self) -> Cow<'_, str> {
        self.doc
            .arena()
            .decoded_name(self.callee().id, self.doc.source())
            .unwrap()
    }
}

impl<'a> Name<'a> {
    pub fn qualifier(self) -> Option<Self> {
        (self.kind() == NodeKind::QualifiedName).then(|| Self(self.node(0)))
    }
    pub fn member(self) -> Self {
        if self.kind() == NodeKind::QualifiedName {
            Self(self.node(1))
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferenceUse<'a> {
    member: Name<'a>,
    kind: ReferenceKind,
    declaration: Option<NodeView<'a>>,
}

impl<'a> core::ops::Deref for ReferenceUse<'a> {
    type Target = Name<'a>;
    fn deref(&self) -> &Self::Target {
        &self.member
    }
}
impl Named for ReferenceUse<'_> {
    fn name(&self) -> Cow<'_, str> {
        self.member.name()
    }
}
impl<'a> ReferenceUse<'a> {
    pub fn reference_kind(self) -> ReferenceKind {
        self.kind
    }
    pub fn declaration(self) -> Option<NodeView<'a>> {
        self.declaration
    }
}

impl<'a> View<'a> for ReferenceUse<'a> {
    fn select(node: NodeView<'a>, ancestors: bool) -> impl Iterator<Item = Self> + 'a {
        let mut cursor = ReferenceCursor::new(node.id, ancestors);
        core::iter::from_fn(move || {
            let r = cursor.advance(node.doc.arena(), node.doc.source())?;
            Some(Self {
                member: Name(NodeView { id: r.node, ..node }),
                kind: r.kind,
                declaration: r.declaration.map(|id| NodeView { id, ..node }),
            })
        })
    }
}

struct Frame {
    node: NodeId,
    index: usize,
    scope: usize,
}

/// Resumable low-level traversal for adapters that cannot hold Rust borrows
/// between calls. As with arena IDs, always supply the same tree and source.
pub struct ReferenceCursor {
    target: NodeId,
    ancestors: bool,
    started: bool,
    inside: bool,
    frames: Vec<Frame>,
    scope: Scope<TextSpan>,
}

impl ReferenceCursor {
    pub fn new(target: NodeId, ancestors: bool) -> Self {
        Self {
            target,
            ancestors,
            started: false,
            inside: false,
            frames: Vec::new(),
            scope: Scope::default(),
        }
    }

    pub fn advance<'s>(&mut self, tree: &ParseArena, source: &'s str) -> Option<Reference<'s>> {
        use NodeKind::*;
        // Only a qualified or dotted name can be both a use and an ancestor.
        // Its parts are never uses. Avoid walking back up the ancestry per hit.
        if self.ancestors && !self.started {
            let parent = tree.nodes[self.target.index()].parent?;
            if !matches!(tree.nodes[parent.index()].kind, QualifiedName | DottedName) {
                return None;
            }
            self.target = parent;
            self.ancestors = false;
        }
        let mut next = if self.started {
            None
        } else {
            self.started = true;
            tree.root()
        };
        loop {
            let Some(id) = next.take() else {
                let frame = self.frames.last_mut()?;
                let kind = tree.nodes[frame.node.index()].kind;
                let mut children = tree.children(frame.node);
                if kind == VariationExpression {
                    children = &children[..1];
                }
                if let Some(c) = children.get(frame.index) {
                    frame.index += 1;
                    next = c.node();
                    continue;
                }
                let f = self.frames.pop().unwrap();
                if f.node == self.target {
                    self.frames.clear();
                    return None;
                }
                match kind {
                    VariableExpression | LambdaExpression => self.scope.truncate(f.scope),
                    VariableDeclaration | QueryVariableDefinition | Parameter => {
                        let token = tree.declaration(f.node)?.name.token()?;
                        let t = tree.tokens[token.index()];
                        if t.state != TokenState::Missing {
                            self.scope.bind(t.span, t.span.text(source), f.node);
                        }
                    }
                    _ => {}
                }
                continue;
            };
            if id == self.target {
                self.inside = true;
            }
            let index = match tree.nodes[id.index()].kind {
                IdentifierName | QuotedName | BracketedName | QualifiedName | DottedName => {
                    if id == self.target {
                        self.frames.clear();
                    }
                    if self.inside
                        && let Some(r) = tree.name_reference(id, source, |name| {
                            self.scope.lookup(name, |s| s.text(source))
                        })
                    {
                        return Some(r);
                    }
                    continue;
                }
                MeasureDefinition | ColumnDefinition | TableDefinition | FunctionDefinition
                | MParameterDefinition | EntityDefinition | VisualAxisClause => 2,
                FormulaDefinitionCompilationUnit => tree
                    .children(id)
                    .iter()
                    .position(|c| {
                        c.token()
                            .is_some_and(|t| tree.tokens[t.index()].kind == TokenKind::EqualsToken)
                    })
                    .map_or(0, |i| i + 1),
                _ => 0,
            };
            self.frames.push(Frame {
                node: id,
                index,
                scope: self.scope.len,
            });
        }
    }
}
