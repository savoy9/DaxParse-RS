//! Borrowed, revision-safe syntax over an owning [`Document`].
use crate::{
    Document, DocumentError, NodeId, NodeKind, TextSpan, TokenId, TokenKind, TokenState, TriviaKind,
};
use crate::{ParseArena, ReferenceKind, references::ReferenceCursor};
use alloc::borrow::Cow;
use alloc::{string::String, vec::Vec};
use core::{iter, ptr};

macro_rules! projection {
    ($name:ident, $($kind:ident)|+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub struct $name<'a>(pub(super) NodeView<'a>);
        impl<'a> core::ops::Deref for $name<'a> {
            type Target=NodeView<'a>;
            fn deref(&self)->&Self::Target { &self.0 }
        }
        impl<'a> View<'a> for $name<'a> {
            fn select(node:NodeView<'a>,ancestors:bool)->impl Iterator<Item=Self>+'a {
                NodeView::select(node,ancestors).filter(|n|matches!(n.kind(),$(NodeKind::$kind)|+)).map(Self)
            }
        }
    }
}
mod generated;
pub use generated::*;
mod expressions;
pub use expressions::{ReferenceRecord, ReferenceUse, Separated, SlotState};
mod splice;

#[cfg(feature = "_bindings")]
#[doc(hidden)]
pub mod bindings {
    pub use super::expressions::argument_state;
    pub use super::splice::splice_list;
    pub use crate::document::{Revision, guarded_edit};
    pub use crate::parser::{Expected, frontier};
    pub fn bound_edit(
        doc: &crate::Document,
        span: crate::TextSpan,
        replacement: alloc::string::String,
    ) -> crate::Edit {
        doc.propose(span, replacement, None)
    }
    pub fn token_view(doc: &crate::Document, id: crate::TokenId) -> super::TokenView<'_> {
        super::TokenView { doc, id }
    }
    pub use crate::references::ReferenceCursor;

    pub fn checked_id(
        doc: &crate::Document,
        node: super::NodeView<'_>,
    ) -> Result<crate::NodeId, crate::DocumentError> {
        core::ptr::eq(doc, node.doc)
            .then_some(node.id)
            .ok_or(crate::DocumentError::ForeignDocument)
    }
}

impl NodeView<'_> {
    pub fn replace_with(self, text: impl Into<String>) -> crate::Edit {
        self.doc.propose(self.span(), text.into(), None)
    }
}

impl TokenView<'_> {
    pub fn replace_with(self, text: impl Into<String>) -> crate::Edit {
        self.doc.propose(self.span(), text.into(), None)
    }
}

impl Document {
    /// Historical values without arena identities.
    pub fn references(&self) -> Vec<ReferenceRecord> {
        self.arena()
            .references(self.source())
            .map(|r| ReferenceRecord {
                kind: r.kind,
                name: r.name.into_owned(),
                qualifier: r.qualifier.map(Cow::into_owned),
                span: self.arena().trimmed_span(r.node),
            })
            .collect()
    }
    pub fn root(&self) -> NodeView<'_> {
        NodeView {
            doc: self,
            id: self.arena().root().unwrap(),
        }
    }

    pub fn token_at(&self, byte: u32) -> Result<TokenView<'_>, DocumentError> {
        if !self.source().is_char_boundary(byte as usize) {
            return Err(DocumentError::InvalidRange);
        }
        self.arena()
            .find_token(self.root().id, byte, true)
            .map(|id| TokenView { doc: self, id })
            .ok_or(DocumentError::InvalidRange)
    }
}

macro_rules! view {
    ($name:ident, $id:ty) => {
        #[derive(Clone, Copy, Debug)]
        pub struct $name<'a> {
            doc: &'a Document,
            id: $id,
        }
        impl PartialEq for $name<'_> {
            fn eq(&self, other: &Self) -> bool {
                ptr::eq(self.doc, other.doc) && self.id == other.id
            }
        }
        impl Eq for $name<'_> {}
        impl<'a> $name<'a> {
            pub fn text(self) -> &'a str {
                self.span().text(self.doc.source())
            }
        }
    };
}
view!(NodeView, NodeId);
view!(TokenView, TokenId);
view!(TriviaView, u32);

/// A typed projection over a subtree, including its starting node.
pub trait View<'a>: Sized {
    fn select(node: NodeView<'a>, ancestors: bool) -> impl Iterator<Item = Self> + 'a;
}

pub trait Named {
    fn name(&self) -> Cow<'_, str>;
}

pub struct Walk<I>(I);

impl<I: Iterator> Iterator for Walk<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

impl<I: Iterator<Item: Named>> Walk<I> {
    pub fn named(self, name: &str) -> impl Iterator<Item = I::Item> {
        self.filter(move |n| n.name().eq_ignore_ascii_case(name))
    }
}

impl<'a> View<'a> for NodeView<'a> {
    fn select(node: NodeView<'a>, ancestors: bool) -> impl Iterator<Item = Self> + 'a {
        let arena = node.doc.arena();
        ancestors
            .then(|| arena.ancestors(node.id))
            .into_iter()
            .flatten()
            .chain(
                (!ancestors)
                    .then(|| iter::once(node.id).chain(arena.descendant_nodes(node.id, false)))
                    .into_iter()
                    .flatten(),
            )
            .map(move |id| Self { id, ..node })
    }
}

impl<'a> NodeView<'a> {
    fn node(self, index: usize) -> Self {
        Self {
            id: self.doc.arena().children(self.id)[index].node().unwrap(),
            ..self
        }
    }
    fn token(self, index: usize) -> TokenView<'a> {
        TokenView {
            doc: self.doc,
            id: self.doc.arena().children(self.id)[index].token().unwrap(),
        }
    }
    fn width(self) -> usize {
        self.doc.arena().children(self.id).len()
    }
    pub fn kind(self) -> NodeKind {
        self.doc.arena().nodes[self.id.index()].kind
    }
    pub fn span(self) -> TextSpan {
        self.doc.arena().trimmed_span(self.id)
    }
    pub fn full_span(self) -> TextSpan {
        self.doc.arena().nodes[self.id.index()].full_span
    }
    pub fn contains_diagnostics(self) -> bool {
        self.doc.arena().nodes[self.id.index()].contains_diagnostics
    }
    pub fn contains_recovery(self) -> bool {
        self.doc.arena().nodes[self.id.index()].contains_recovery
    }
    pub fn parent(self) -> Option<Self> {
        self.doc.arena().nodes[self.id.index()]
            .parent
            .map(|id| Self { id, ..self })
    }
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + 'a {
        self.doc
            .arena()
            .children(self.id)
            .iter()
            .filter_map(move |c| c.node().map(|id| Self { id, ..self }))
    }
    pub fn tokens(self) -> impl Iterator<Item = TokenView<'a>> + 'a {
        self.doc
            .arena()
            .descendant_tokens(self.id, false)
            .map(move |id| TokenView { doc: self.doc, id })
    }
    pub fn walk<V: View<'a>>(self) -> Walk<impl Iterator<Item = V> + 'a> {
        Walk(V::select(self, false))
    }
    pub fn ancestors<V: View<'a>>(self) -> Walk<impl Iterator<Item = V> + 'a> {
        Walk(V::select(self, true))
    }
    /// Only a structured skipped run has an owner instead of a normal parent.
    pub fn owner_token(self) -> Option<TokenView<'a>> {
        self.doc
            .arena()
            .trivia_owner(self.id)
            .map(|id| TokenView { doc: self.doc, id })
    }
}

impl<'a> TokenView<'a> {
    pub fn kind(self) -> TokenKind {
        self.doc.arena().tokens[self.id.index()].kind
    }
    pub fn span(self) -> TextSpan {
        self.doc.arena().tokens[self.id.index()].span
    }
    pub fn value_text(self) -> Cow<'a, str> {
        self.doc.arena().tokens[self.id.index()].value_text(self.doc.source())
    }
    pub fn is_missing(self) -> bool {
        self.doc.arena().tokens[self.id.index()].state == TokenState::Missing
    }
    pub fn parent(self) -> NodeView<'a> {
        NodeView {
            doc: self.doc,
            id: self.doc.arena().token_parent(self.id).unwrap(),
        }
    }
    fn trivia(self, trailing: bool) -> impl ExactSizeIterator<Item = TriviaView<'a>> + 'a {
        let arena = self.doc.arena();
        let t = arena.tokens[self.id.index()];
        let (start, end) = if trailing {
            (t.trailing_start, arena.trivia_end(self.id.index()) as u32)
        } else {
            (t.leading_start, t.trailing_start)
        };
        (start..end).map(move |id| TriviaView { doc: self.doc, id })
    }
    pub fn leading_trivia(self) -> impl ExactSizeIterator<Item = TriviaView<'a>> + 'a {
        self.trivia(false)
    }
    pub fn trailing_trivia(self) -> impl ExactSizeIterator<Item = TriviaView<'a>> + 'a {
        self.trivia(true)
    }
}

impl<'a> TriviaView<'a> {
    pub fn kind(self) -> TriviaKind {
        self.doc.arena().trivia[self.id as usize].kind
    }
    pub fn span(self) -> TextSpan {
        self.doc.arena().trivia[self.id as usize].span
    }
    pub fn structure(self) -> Option<NodeView<'a>> {
        self.doc
            .arena()
            .structure(self.id)
            .map(|id| NodeView { doc: self.doc, id })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name<'a>(NodeView<'a>);

impl<'a> core::ops::Deref for Name<'a> {
    type Target = NodeView<'a>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> View<'a> for Name<'a> {
    fn select(node: NodeView<'a>, ancestors: bool) -> impl Iterator<Item = Self> + 'a {
        use NodeKind::*;
        NodeView::select(node, ancestors)
            .filter(|n| {
                matches!(
                    n.kind(),
                    IdentifierName | BracketedName | QuotedName | DottedName | QualifiedName
                )
            })
            .map(Self)
    }
}

impl Named for Name<'_> {
    fn name(&self) -> Cow<'_, str> {
        self.doc
            .arena()
            .decoded_name(self.id, self.doc.source())
            .unwrap()
    }
}
