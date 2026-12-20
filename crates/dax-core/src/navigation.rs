use crate::{
    Diagnostic, NodeId, NodeKind, ParseArena, TaggedChild, TextSpan, TokenId, Trivia, TriviaKind,
};
use alloc::{string::String, vec::Vec};
use core::iter;

// Separate the visit to a token from its expansion so a leading skipped
// run is visited in source order, before the token that owns it.
enum Visit {
    Child(TaggedChild),
    Token(TokenId),
    Trivia(u32),
}

impl ParseArena {
    pub fn token_parent(&self, token: TokenId) -> Option<NodeId> {
        self.token_parents.get(token.index()).copied().flatten()
    }

    pub fn ancestors_and_self(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        iter::successors(Some(node), |id| self.nodes[id.index()].parent)
    }

    pub fn ancestors(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.ancestors_and_self(node).skip(1)
    }

    fn walk(
        &self,
        node: NodeId,
        structured: bool,
        trivia: bool,
    ) -> impl Iterator<Item = Visit> + '_ {
        let mut stack: Vec<_> = self
            .children(node)
            .iter()
            .rev()
            .copied()
            .map(Visit::Child)
            .collect();
        iter::from_fn(move || {
            loop {
                let visit = stack.pop()?;
                match visit {
                    Visit::Child(child) => {
                        if let Some(id) = child.node() {
                            stack.extend(self.children(id).iter().rev().copied().map(Visit::Child));
                        } else {
                            let id = child.token().unwrap();
                            if !trivia && !structured {
                                return Some(Visit::Token(id));
                            }
                            let t = self.tokens[id.index()];
                            let end = t.trailing_start + self.trivia(id).1.len() as u32;
                            stack.extend((t.trailing_start..end).rev().map(Visit::Trivia));
                            stack.push(Visit::Token(id));
                            stack.extend(
                                (t.leading_start..t.trailing_start).rev().map(Visit::Trivia),
                            );
                            continue;
                        }
                    }
                    Visit::Trivia(i) => {
                        if structured
                            && self.trivia[i as usize].kind == TriviaKind::SkippedTokensTrivia
                            && let Some(n) = self.structure(i)
                        {
                            stack.push(Visit::Child(n.into()));
                        }
                        if !trivia {
                            continue;
                        }
                    }
                    Visit::Token(_) => {}
                }
                return Some(visit);
            }
        })
    }

    /// Depth-first preorder excluding `node`. Structured mode enters skipped
    /// runs before emitting their owning tokens.
    pub fn descendant_nodes_and_tokens(
        &self,
        node: NodeId,
        structured: bool,
    ) -> impl Iterator<Item = TaggedChild> + '_ {
        self.walk(node, structured, false).map(|item| match item {
            Visit::Child(c) => c,
            Visit::Token(t) => t.into(),
            Visit::Trivia(_) => unreachable!(),
        })
    }
    pub fn descendant_nodes(
        &self,
        node: NodeId,
        structured: bool,
    ) -> impl Iterator<Item = NodeId> + '_ {
        self.descendant_nodes_and_tokens(node, structured)
            .filter_map(TaggedChild::node)
    }
    pub fn descendant_tokens(
        &self,
        node: NodeId,
        structured: bool,
    ) -> impl Iterator<Item = TokenId> + '_ {
        self.descendant_nodes_and_tokens(node, structured)
            .filter_map(TaggedChild::token)
    }
    pub fn descendant_trivia(
        &self,
        node: NodeId,
        structured: bool,
    ) -> impl Iterator<Item = &Trivia> {
        self.walk(node, structured, true).filter_map(|v| match v {
            Visit::Trivia(i) => Some(&self.trivia[i as usize]),
            _ => None,
        })
    }
    pub fn diagnostics(&self) -> impl ExactSizeIterator<Item = &Diagnostic> {
        self.diagnostics.iter()
    }

    /// Reconstruct through the actual tokens and trivia, not a source slice.
    pub fn to_full_string(&self, node: NodeId, source: &str) -> String {
        let mut text = String::with_capacity(self.nodes[node.index()].full_span.length as usize);
        for item in self.walk(node, true, true) {
            let span = match item {
                Visit::Token(t) => self.tokens[t.index()].span,
                Visit::Trivia(i)
                    if self.trivia[i as usize].kind != TriviaKind::SkippedTokensTrivia =>
                {
                    self.trivia[i as usize].span
                }
                _ => continue,
            };
            text.push_str(span.text(source));
        }
        text
    }

    pub fn full_span(&self, child: TaggedChild) -> TextSpan {
        if let Some(n) = child.node() {
            self.nodes[n.index()].full_span
        } else {
            self.token_full_span(child.token().unwrap())
        }
    }

    /// Exclude outer trivia, ignoring missing and other zero-full-width leaves.
    pub fn trimmed_span(&self, node: NodeId) -> TextSpan {
        let full = self.nodes[node.index()].full_span;
        if full.length == 0 {
            return full;
        }
        let edge = |mut id: NodeId, first: bool| loop {
            let children = self.children(id);
            let nonempty = |c: &&TaggedChild| self.full_span(**c).length != 0;
            let child = if first {
                children.iter().find(nonempty)
            } else {
                children.iter().rfind(nonempty)
            }
            .unwrap();
            if let Some(t) = child.token() {
                break self.tokens[t.index()].span;
            }
            id = child.node().unwrap();
        };
        TextSpan::bounds(edge(node, true).start, edge(node, false).end())
    }

    /// Byte offsets in outer trivia select its owner unless `inside_trivia`
    /// requests the skipped token. At the end, include zero-width tokens.
    pub fn find_token(
        &self,
        mut node: NodeId,
        position: u32,
        inside_trivia: bool,
    ) -> Option<TokenId> {
        let full = self.nodes[node.index()].full_span;
        if position < full.start || position > full.end() {
            return None;
        }
        if position == full.end() {
            // Start at the right edge (usually EOF). Keep earlier siblings
            // only for backtracking past tokenless recovery nodes.
            let mut children = self.children(node);
            let mut pending = Vec::new();
            loop {
                if let Some((child, rest)) = children.split_last() {
                    if let Some(t) = child.token() {
                        return Some(t);
                    }
                    if !rest.is_empty() {
                        pending.push(rest);
                    }
                    children = self.children(child.node()?);
                } else {
                    children = pending.pop()?;
                }
            }
        }
        loop {
            let children = self.children(node);
            let i = children.partition_point(|&child| self.full_span(child).end() <= position);
            let child = children.get(i)?;
            if let Some(id) = child.node() {
                node = id;
                continue;
            }
            let t = child.token()?;
            if inside_trivia
                && let Some(v) = self.trivia(t).0.first()
                && v.kind == TriviaKind::SkippedTokensTrivia
                && position < v.span.end()
            {
                node = self.structure(self.tokens[t.index()].leading_start)?;
                continue;
            }
            return Some(t);
        }
    }

    pub fn find_node(
        &self,
        root: NodeId,
        span: TextSpan,
        inside_trivia: bool,
        innermost: bool,
    ) -> Option<NodeId> {
        let end = span.start.checked_add(span.length)?;
        if end > self.nodes[root.index()].full_span.end() {
            return None;
        }
        let mut node = match self.find_token(root, span.start, inside_trivia) {
            Some(t) => self.token_parent(t)?,
            None if self.nodes[root.index()].full_span == span => root,
            None => return None,
        };
        while node != root {
            let n = self.nodes[node.index()];
            let Some(parent) = n.parent else {
                break;
            };
            if n.full_span.start <= span.start
                && end <= n.full_span.end()
                && (innermost || self.nodes[parent.index()].full_span != n.full_span)
            {
                break;
            }
            node = parent;
        }
        Some(node)
    }

    fn adjacent(&self, token: TokenId, step: isize, include_zero_width: bool) -> Option<TokenId> {
        let structure = |t| {
            self.token_parent(t)
                .filter(|n| self.nodes[n.index()].kind == NodeKind::SkippedTokens)
        };
        // A pending skipped run may straddle synthesized missing tokens in
        // storage, but its ordered child slice contains exactly its own IDs.
        if let Some(run) = structure(token) {
            let children = self.children(run);
            let mut i = children
                .binary_search_by_key(&token.index(), |c| c.token().unwrap().index())
                .ok()?;
            loop {
                i = i.checked_add_signed(step)?;
                let candidate = children.get(i)?.token()?;
                if include_zero_width || self.token_full_span(candidate).length != 0 {
                    return Some(candidate);
                }
            }
        }
        let mut i = token.index();
        loop {
            i = i.checked_add_signed(step)?;
            self.tokens.get(i)?;
            let candidate = TokenId::new(i as u32)?;
            if structure(candidate).is_some() {
                continue;
            }
            if include_zero_width || self.token_full_span(candidate).length != 0 {
                return Some(candidate);
            }
        }
    }

    pub fn next_token(&self, token: TokenId, include_zero_width: bool) -> Option<TokenId> {
        self.adjacent(token, 1, include_zero_width)
    }
    pub fn prev_token(&self, token: TokenId, include_zero_width: bool) -> Option<TokenId> {
        self.adjacent(token, -1, include_zero_width)
    }
}
