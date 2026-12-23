//! Independent, on-demand questions about one lossless DAX document.
mod correction;
mod explain;
mod proposal;
mod rename;
pub use proposal::{Change, Decision, Proposal, Reason, Refusal};
mod grammar;
pub use explain::Explanation;
mod scope;
use dax_analysis::bindings::Cache;
use dax_core::syntax::{
    SlotState, TokenView,
    bindings::{Revision, argument_state, token_view},
};
use dax_core::{
    Document, DocumentError, NodeKind as N, ParseArena, TextSpan, TokenId, TokenKind as K,
    TokenState,
};
pub use grammar::{Expectations, Expected};
pub use scope::Definition;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    Complete,
    Partial,
    Unavailable,
}

#[derive(Debug)]
pub struct Fact<T> {
    pub confidence: Confidence,
    pub value: T,
}

#[derive(Debug)]
pub struct ActiveCall {
    pub callee: TextSpan,
    pub position: usize,
    /// None for prospective positions and token-only fallback.
    pub slot: Option<SlotState>,
}

pub struct Editor {
    revision: Revision,
    cache: Cache,
}

impl Editor {
    pub fn new(doc: &Document) -> Self {
        Self {
            revision: Revision::of(doc),
            cache: Cache::default(),
        }
    }

    pub fn cursor(&mut self, doc: &Document, byte: u32) -> Result<Cursor, DocumentError> {
        match self.revision.check(doc) {
            Err(DocumentError::StaleRevision) => *self = Self::new(doc),
            result => result?,
        }
        if !doc.source().is_char_boundary(byte as usize) {
            return Err(DocumentError::InvalidRange);
        }
        Ok(Cursor {
            revision: self.revision.clone(),
            byte,
        })
    }
}

#[derive(Debug)]
pub struct Cursor {
    revision: Revision,
    byte: u32,
}

impl Cursor {
    /// Nearest real spelling on each side, skipping trivia. Inside a token both are the same.
    pub fn neighbors<'a>(
        &self,
        doc: &'a Document,
    ) -> Result<[Option<TokenView<'a>>; 2], DocumentError> {
        self.revision.check(doc)?;
        Ok(neighbors(doc.arena(), self.byte).map(|side| side.map(|id| token_view(doc, id))))
    }

    pub fn calls(&self, doc: &Document) -> Result<Fact<Vec<ActiveCall>>, DocumentError> {
        self.revision.check(doc)?;
        Ok(calls(doc.arena(), self.byte))
    }
}

fn neighbors(tree: &ParseArena, byte: u32) -> [Option<TokenId>; 2] {
    let at = |i: usize| TokenId::new(i as u32);
    let tokens = &tree.tokens;
    let i = if tree.skipped.is_empty() {
        tokens.partition_point(|t| t.span.start < byte)
    } else {
        // Missing tokens can straddle a skipped run in storage. The tree
        // already indexes both the run and its real spellings in source order.
        let id = tree.find_token(tree.root().unwrap(), byte, true).unwrap();
        id.index() + usize::from(tokens[id.index()].span.start < byte)
    };
    let left = tokens[..i]
        .iter()
        .rposition(|t| t.span.length != 0)
        .and_then(at);
    let right = left
        .filter(|id| tokens[id.index()].span.end() > byte)
        .or_else(|| {
            tokens[i..]
                .iter()
                .position(|t| t.span.length != 0)
                .and_then(|j| at(i + j))
        });
    [left, right]
}

fn calls(tree: &ParseArena, byte: u32) -> Fact<Vec<ActiveCall>> {
    let mut result = Fact {
        confidence: Confidence::Complete,
        value: Vec::new(),
    };
    let Some(left) = neighbors(tree, byte)[0] else {
        return result;
    };
    let mut parent = tree.token_parent(left);
    if parent.is_some_and(|p| tree.nodes[p.index()].kind == N::UnknownStatement)
        || !tree.skipped.is_empty() && !in_intact_statement(tree, left, byte)
    {
        return recovered_calls(tree, byte, left);
    }
    while let Some(id) = parent {
        let node = tree.nodes[id.index()];
        parent = node.parent;
        if node.kind != N::ArgumentList {
            continue;
        }
        let list = tree.children(id);
        let close = tree.tokens[list.last().unwrap().token().unwrap().index()];
        if close.span.start < byte && close.state != TokenState::Missing {
            continue;
        }
        let (pairs, _) = list[1..list.len() - 1].as_chunks::<2>();
        let position = pairs.partition_point(|pair| {
            tree.tokens[pair[1].token().unwrap().index()].span.start < byte
        });
        result.value.push(call(tree, id, position));
    }
    result
}

fn in_intact_statement(tree: &ParseArena, left: TokenId, byte: u32) -> bool {
    // EVALUATE restarts delimiter balancing only once the keyword is complete.
    let token = tree.tokens[left.index()];
    if token.kind == K::EvaluateKeyword && token.span.end() > byte {
        return false;
    }
    tree.token_parent(left).is_some_and(|p| {
        tree.ancestors_and_self(p).any(|id| {
            let node = tree.nodes[id.index()];
            node.kind == N::EvaluateStatement && !node.contains_recovery
        })
    })
}

fn call(tree: &ParseArena, list: dax_core::NodeId, position: usize) -> ActiveCall {
    let parent = tree.nodes[list.index()].parent.unwrap();
    ActiveCall {
        callee: tree.trimmed_span(tree.children(parent)[0].node().unwrap()),
        position,
        slot: tree
            .children(list)
            .get(1 + position * 2)
            .and_then(|c| c.node())
            .and_then(|id| argument_state(tree, id)),
    }
}

// A skipped run may have no syntax ancestors. Balance only retained delimiters;
// never attach the synthetic list/argument identities of a guessed call.
fn recovered_calls(tree: &ParseArena, byte: u32, left: TokenId) -> Fact<Vec<ActiveCall>> {
    let unavailable = || Fact {
        confidence: Confidence::Unavailable,
        value: vec![],
    };
    let mut stack = Vec::new();
    let mut start = 0;
    let mut confidence = Confidence::Complete;
    if tree.nodes[tree.root().unwrap().index()].kind == N::QueryCompilationUnit
        && let Some(i) = tree.tokens[..=left.index()].iter().rposition(|t| {
            t.span.end() <= byte
                && t.span.length != 0
                && matches!(t.kind, K::EvaluateKeyword | K::DefineKeyword)
        })
    {
        start = i + 1;
        let keyword = TokenId::new(i as u32).unwrap();
        if tree
            .token_parent(keyword)
            .is_some_and(|p| tree.nodes[p.index()].kind == N::SkippedTokens)
        {
            confidence = Confidence::Partial;
        }
    }
    for (i, t) in tree.tokens.iter().enumerate().skip(start) {
        if t.span.length == 0 {
            continue;
        }
        if t.span.end() > byte {
            break;
        }
        let id = TokenId::new(i as u32).unwrap();
        match t.kind {
            K::OpenParenToken | K::OpenBraceToken => {
                stack.push((t.kind, id, 0));
            }
            K::CloseParenToken | K::CloseBraceToken => {
                let Some((kind, open, ..)) = stack.pop() else {
                    return unavailable();
                };
                if (kind == K::OpenParenToken) != (t.kind == K::CloseParenToken) {
                    return unavailable();
                }
                // Recovery can attach a skipped call's closer to an outer list.
                // Its apparent remaining slots no longer have a reliable identity.
                if tree.token_parent(open) != tree.token_parent(id) {
                    return unavailable();
                }
            }
            K::CommaToken => {
                if let Some((_, _, pos)) = stack.last_mut() {
                    *pos += 1
                }
            }
            _ => {}
        }
    }
    let mut result = Fact {
        confidence,
        value: Vec::new(),
    };
    for (kind, id, pos) in stack.into_iter().rev() {
        if kind != K::OpenParenToken {
            continue;
        }
        let Some(parent) = tree.token_parent(id) else {
            return unavailable();
        };
        match tree.nodes[parent.index()].kind {
            N::ArgumentList => {
                let list = tree.children(parent);
                let close = tree.tokens[list.last().unwrap().token().unwrap().index()];
                if close.state != TokenState::Missing && close.span.start < byte {
                    return unavailable();
                }
                result.value.push(call(tree, parent, pos));
            }
            N::SkippedTokens | N::UnknownStatement => {
                result.confidence = Confidence::Partial;
                let mut before = tree.tokens[start..id.index()]
                    .iter()
                    .rev()
                    .filter(|t| t.span.length != 0);
                let segment = |k| matches!(k, K::IdentifierToken | K::TotalKeyword);
                if let Some(t) = before.next().filter(|t| segment(t.kind)) {
                    let mut first = t.span.start;
                    while before.next().is_some_and(|t| t.kind == K::DotToken) {
                        let Some(part) = before.next().filter(|t| segment(t.kind)) else {
                            return unavailable();
                        };
                        first = part.span.start;
                    }
                    result.value.push(ActiveCall {
                        callee: TextSpan {
                            start: first,
                            length: t.span.end() - first,
                        },
                        position: pos,
                        slot: None,
                    });
                }
            }
            _ => {}
        }
    }
    result
}

#[doc(hidden)]
#[cfg(feature = "_bindings")]
pub mod bindings {
    pub use super::correction::correction;
    pub use super::explain::evidence;
    pub use super::proposal::pack;
    pub use super::rename::rename;
    pub use super::scope::navigation;
    use super::*;

    pub fn expectations(
        tree: &ParseArena,
        source: &str,
        options: dax_core::ParseOptions,
        byte: u32,
    ) -> Vec<String> {
        expected_words(grammar::at(tree, source, options, byte))
    }
    pub(super) fn expected_words(fact: Fact<Expectations>) -> Vec<String> {
        let mut out = vec![
            format!("{:?}", fact.confidence),
            fact.value.can_terminate.to_string(),
        ];
        for item in fact.value.items {
            out.push(item.role.into());
            out.push(item.spelling.unwrap_or("").into());
        }
        out
    }

    pub fn adjacent(tree: &ParseArena, byte: u32) -> Vec<u32> {
        neighbors(tree, byte)
            .map(|id| id.map_or(0, |t| t.index() as u32 + 1))
            .to_vec()
    }

    pub fn arguments(
        tree: &ParseArena,
        byte: u32,
        span: impl Fn(TextSpan) -> (u32, u32),
    ) -> Vec<u32> {
        let result = calls(tree, byte);
        let mut words = vec![result.confidence as u32];
        for call in result.value {
            let (start, length) = span(call.callee);
            words.extend([
                start,
                length,
                call.position as u32,
                call.slot.map_or(0, |s| 1 + s as u32),
            ]);
        }
        words
    }
}
