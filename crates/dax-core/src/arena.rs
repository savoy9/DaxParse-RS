use crate::{DiagCode, NodeKind, Severity, TokenKind, TriviaKind};
use alloc::{borrow::Cow, boxed::Box, string::String, vec::Vec};
use core::{num::NonZeroU32, ops::Range, slice::SliceIndex};

/// Half-open UTF-8 byte range in the original source, not an oracle UTF-16 span.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextSpan {
    pub start: u32,
    pub length: u32,
}

impl TextSpan {
    pub fn end(self) -> u32 {
        self.start + self.length
    }

    pub(crate) fn bounds(start: u32, end: u32) -> Self {
        Self {
            start,
            length: end - start,
        }
    }

    pub fn text(self, source: &str) -> &str {
        let start = self.start as usize;
        slice(slice(source, start..), ..self.length as usize)
    }
}

/// Index `text` without the standard failure message, which would link its
/// formatting code into every WASM build.
#[inline]
pub(crate) fn slice<R: SliceIndex<str, Output = str>>(text: &str, range: R) -> &str {
    text.get(range).unwrap()
}

const TOKEN_BIT: u32 = 1 << 31;

// One-based storage keeps Option<NodeId> compact; the high bit tags tokens.
macro_rules! arena_id {
    ($id:ident) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $id(NonZeroU32);

        impl $id {
            pub const fn new(index: u32) -> Option<Self> {
                if index >= TOKEN_BIT - 1 {
                    return None;
                }
                Some(Self(NonZeroU32::new(index + 1).unwrap()))
            }

            pub const fn index(self) -> usize {
                (self.0.get() - 1) as usize
            }
        }
    };
}

arena_id!(NodeId);
arena_id!(TokenId);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaggedChild(u32);

impl From<NodeId> for TaggedChild {
    fn from(id: NodeId) -> Self {
        Self(id.0.get())
    }
}

impl From<TokenId> for TaggedChild {
    fn from(id: TokenId) -> Self {
        Self(id.0.get() | TOKEN_BIT)
    }
}

impl TaggedChild {
    pub fn node(self) -> Option<NodeId> {
        (self.0 & TOKEN_BIT == 0).then(|| NodeId(NonZeroU32::new(self.0).unwrap()))
    }

    pub fn token(self) -> Option<TokenId> {
        (self.0 & TOKEN_BIT != 0).then(|| TokenId(NonZeroU32::new(self.0 & !TOKEN_BIT).unwrap()))
    }
}

/// A terminal remainder is terminated, but unlike an ordinary bad token
/// acts as logical EOF. Missing tokens exist only in the parsed tree.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenState {
    Terminated,
    Unterminated,
    TerminalRecovery,
    Missing,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Token {
    pub span: TextSpan,
    pub leading_start: u32,
    pub trailing_start: u32,
    pub kind: TokenKind,
    pub state: TokenState,
    pub contains_diagnostics: bool,
    pub owns_diagnostics: bool,
}

impl Token {
    /// Decode on demand from the original source. Only doubled closing
    /// delimiters require a new string, including in an unterminated token.
    pub fn value_text<'src>(&self, source: &'src str) -> Cow<'src, str> {
        let mut decoded = String::new();
        match self.borrow_or_append(source, &mut decoded) {
            Some(span) => Cow::Borrowed(span.text(source)),
            None => Cow::Owned(decoded),
        }
    }

    pub(crate) fn borrow_or_append(&self, source: &str, decoded: &mut String) -> Option<TextSpan> {
        let raw = self.span.text(source);
        if self.state == TokenState::Missing {
            return Some(TextSpan::default());
        }
        let (prefix, doubled) = match self.kind {
            TokenKind::StringLiteralToken => (1, "\"\""),
            TokenKind::DateLiteralToken => (3, "\"\""),
            TokenKind::BracketedIdentifierToken => (1, "]]"),
            TokenKind::QuotedIdentifierToken => (1, "''"),
            _ => return Some(self.span),
        };
        let end = raw.len() - usize::from(self.state == TokenState::Terminated);
        let body = slice(raw, prefix..end);
        let span = TextSpan {
            start: self.span.start + prefix as u32,
            length: body.len() as u32,
        };
        // Core's substring search is vectorized natively, but not for WASM.
        if cfg!(not(target_family = "wasm")) && body.len() >= 32 && !body.contains(doubled) {
            return Some(span);
        }
        let close = doubled.as_bytes()[0];
        let bytes = body.as_bytes();
        let mut start = 0;
        let mut cursor = 0;
        while cursor < bytes.len() {
            cursor += crate::lexer::find_byte(&bytes[cursor..], close);
            if cursor == bytes.len() {
                break;
            }
            cursor += 1;
            if bytes.get(cursor) == Some(&close) {
                if start == 0 {
                    decoded.reserve(body.len() - 1);
                }
                decoded.push_str(slice(body, start..cursor));
                cursor += 1;
                start = cursor;
            }
        }
        if start == 0 {
            return Some(span);
        }
        decoded.push_str(slice(body, start..));
        None
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Trivia {
    pub span: TextSpan,
    pub kind: TriviaKind,
    pub terminated: bool,
    pub contains_diagnostics: bool,
    pub owns_diagnostics: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct Node {
    pub full_span: TextSpan,
    pub parent: Option<NodeId>,
    pub first_child: u32,
    pub kind: NodeKind,
    pub contains_recovery: bool,
    pub contains_diagnostics: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub span: TextSpan,
    pub code: DiagCode,
    pub severity: Severity,
}

/// The diagnostic span alone does not identify its owner, especially for
/// skipped runs and coincident zero-width missing tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticOwner {
    Token(TokenId),
    Trivia(u32),
    Node(NodeId),
}

/// Append each node alongside its direct children, and each token alongside
/// its leading then trailing trivia. The next record bounds each slice, so a
/// wide list or long comment run needs no small-count overflow representation.
#[derive(Default, Debug)]
pub struct ParseArena {
    pub nodes: Vec<Node>,
    pub children: Vec<TaggedChild>,
    pub tokens: Vec<Token>,
    pub trivia: Vec<Trivia>,
    /// Sparse links from SkippedTokensTrivia indices to SkippedTokens nodes.
    pub skipped: Vec<(u32, NodeId)>,
    pub diagnostics: Vec<Diagnostic>,
    /// Parallel to diagnostics, preserving ownership through stable ordering.
    pub diagnostic_owners: Vec<DiagnosticOwner>,
    pub(crate) token_parents: Vec<Option<NodeId>>,
    pub(crate) workspace: Option<Box<crate::parser::Workspace>>,
}

impl ParseArena {
    pub(crate) fn reserve_lex(&mut self, bytes: usize, max_elements: usize, store_trivia: bool) {
        // Bound speculation for long comments, literals and terminal remainders.
        let bytes = bytes.min(128 * 1024);
        if self.tokens.capacity() == 0 {
            self.tokens
                .reserve_exact(bytes.div_ceil(10).min(max_elements) + 1);
        }
        if store_trivia && self.trivia.capacity() == 0 {
            self.trivia
                .reserve_exact(bytes.div_ceil(8).min(max_elements));
        }
    }

    pub(crate) fn reserve_parse(&mut self) {
        if self.nodes.capacity() == 0 {
            let tokens = self.tokens.len();
            // Allow one extra node per five tokens plus the compilation unit,
            // capping that headroom at 25% for short expressions.
            let extra = tokens.div_ceil(4).min(tokens.div_ceil(5) + 1);
            let nodes = tokens + extra;
            self.token_parents.reserve_exact(tokens);
            self.nodes.reserve_exact(nodes);
            self.children.reserve_exact(tokens + nodes - 1);
        }
    }

    pub fn root(&self) -> Option<NodeId> {
        NodeId::new(self.nodes.len().checked_sub(1)? as u32)
    }

    #[inline]
    pub fn token_full_span(&self, id: TokenId) -> TextSpan {
        let token = &self.tokens[id.index()];
        let end = self.trivia_end(id.index());
        let split = token.trailing_start as usize;
        if token.leading_start == token.trailing_start && split == end {
            return token.span;
        }
        let start = if token.leading_start == token.trailing_start {
            token.span.start
        } else {
            self.trivia[token.leading_start as usize].span.start
        };
        let end = if split == end {
            token.span.end()
        } else {
            self.trivia[end - 1].span.end()
        };
        TextSpan::bounds(start, end)
    }

    pub fn structure(&self, trivia_index: u32) -> Option<NodeId> {
        self.skipped
            .binary_search_by_key(&trivia_index, |&(i, _)| i)
            .ok()
            .map(|i| self.skipped[i].1)
    }

    pub fn children(&self, id: NodeId) -> &[TaggedChild] {
        &self.children[self.child_range(id)]
    }

    #[inline]
    pub(crate) fn child_range(&self, id: NodeId) -> Range<usize> {
        let i = id.index();
        let end = self
            .nodes
            .get(i + 1)
            .map_or(self.children.len(), |next| next.first_child as usize);
        self.nodes[i].first_child as usize..end
    }

    #[inline]
    pub(crate) fn trivia_end(&self, i: usize) -> usize {
        self.tokens
            .get(i + 1)
            .map_or(self.trivia.len(), |next| next.leading_start as usize)
    }

    #[inline]
    pub fn trivia(&self, id: TokenId) -> (&[Trivia], &[Trivia]) {
        let token = &self.tokens[id.index()];
        let end = self.trivia_end(id.index());
        let split = token.trailing_start as usize;
        (
            &self.trivia[token.leading_start as usize..split],
            &self.trivia[split..end],
        )
    }

    /// Invalidates all IDs but retains allocations for the next source.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.children.clear();
        self.tokens.clear();
        self.trivia.clear();
        self.skipped.clear();
        self.diagnostics.clear();
        self.diagnostic_owners.clear();
        self.token_parents.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_do_not_alias_at_index_boundaries() {
        for i in [0, TOKEN_BIT - 2] {
            let node = NodeId::new(i).unwrap();
            let token = TokenId::new(i).unwrap();
            assert_eq!(TaggedChild::from(node).node(), Some(node));
            assert_eq!(TaggedChild::from(node).token(), None);
            assert_eq!(TaggedChild::from(token).token(), Some(token));
            assert_eq!(TaggedChild::from(token).node(), None);
        }
        assert!(NodeId::new(TOKEN_BIT - 1).is_none());
        assert!(TokenId::new(u32::MAX).is_none());
    }

    #[test]
    fn empty_lists_and_large_trivia_runs_survive_packing() {
        let mut arena = ParseArena::default();
        let id = NodeId::new(0).unwrap();
        let token = TokenId::new(0).unwrap();
        let empty = Node {
            full_span: TextSpan::default(),
            parent: NodeId::new(1),
            first_child: 0,
            kind: NodeKind::OmittedArgument,
            contains_recovery: false,
            contains_diagnostics: false,
        };
        arena.nodes.extend([
            empty,
            Node {
                kind: NodeKind::ArgumentList,
                parent: None,
                ..empty
            },
        ]);
        arena.children.extend([TaggedChild::from(id), token.into()]);
        assert!(arena.children(id).is_empty());
        assert_eq!(arena.children(empty.parent.unwrap()).len(), 2);

        let eof = Token {
            span: TextSpan::default(),
            leading_start: 0,
            trailing_start: 70_000,
            kind: TokenKind::EndOfFileToken,
            state: TokenState::Terminated,
            contains_diagnostics: false,
            owns_diagnostics: false,
        };
        arena.tokens.push(eof);
        arena.trivia.resize(
            70_000,
            Trivia {
                span: TextSpan::default(),
                kind: TriviaKind::EndOfLineTrivia,
                terminated: true,
                contains_diagnostics: false,
                owns_diagnostics: false,
            },
        );
        let (leading, trailing) = arena.trivia(token);
        assert_eq!(leading.len(), 70_000);
        assert!(trailing.is_empty());
        let capacity = arena.trivia.capacity();
        arena.clear();
        assert!(arena.trivia.is_empty() && arena.nodes.is_empty() && arena.children.is_empty());
        assert_eq!(arena.trivia.capacity(), capacity);
    }
}
