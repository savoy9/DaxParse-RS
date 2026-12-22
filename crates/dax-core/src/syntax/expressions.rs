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
    // A skipped run precedes the separator in token storage even when a
    // synthesized closer defers attachment of its trivia to an outer token.
    let skipped = || {
        !tree.skipped.is_empty()
            && arg.full_span.length != 0
            && tree
                .token_parents
                .get(tree.edge_token(id, false).index() + 1)
                .copied()
                .flatten()
                .is_some_and(|owner| tree.nodes[owner.index()].kind == NodeKind::SkippedTokens)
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
        let mut cursor = ReferenceCursor::new(node.doc.arena(), node.id, ancestors);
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
