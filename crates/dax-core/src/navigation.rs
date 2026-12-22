use crate::{
    Diagnostic, NodeId, NodeKind, ParseArena, TaggedChild, TextSpan, TokenId, Trivia, TriviaKind,
};
use alloc::{string::String, vec::Vec};
use core::iter;

impl ParseArena {
    /// Reverse the structured trivia edge, without entering the ordinary child tree.
    pub fn trivia_owner(&self, node: NodeId) -> Option<TokenId> {
        if self.nodes[node.index()].kind != NodeKind::SkippedTokens {
            return None;
        }
        let &(index, _) = self.skipped.iter().find(|&&(_, id)| id == node)?;
        let i = self
            .tokens
            .partition_point(|t| t.leading_start <= index)
            .checked_sub(1)?;
        TokenId::new(i as u32)
    }

    /// Decode one name, joining dotted parts and omitting the qualifier of a column.
    pub fn decoded_name<'a>(
        &self,
        id: NodeId,
        source: &'a str,
    ) -> Option<alloc::borrow::Cow<'a, str>> {
        use NodeKind::*;
        match self.nodes[id.index()].kind {
            QualifiedName => self.decoded_name(self.qualified_name(id)?.1, source),
            DottedName => {
                let mut name = String::new();
                for (index, part) in self
                    .children(id)
                    .iter()
                    .filter_map(|c| c.node())
                    .enumerate()
                {
                    if index != 0 {
                        name.push('.');
                    }
                    name.push_str(&self.decoded_name(part, source)?);
                }
                Some(name.into())
            }
            IdentifierName | QuotedName | BracketedName => {
                Some(self.tokens[self.children(id).first()?.token()?.index()].value_text(source))
            }
            _ => None,
        }
    }

    pub fn token_parent(&self, token: TokenId) -> Option<NodeId> {
        self.token_parents.get(token.index()).copied().flatten()
    }

    pub fn ancestors_and_self(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        iter::successors(Some(node), |id| self.nodes[id.index()].parent)
    }

    pub fn ancestors(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.ancestors_and_self(node).skip(1)
    }

    // Keep one continuation per branching ancestor, not one per sibling.
    // Reverse sibling order also lets end-position lookup backtrack past empty nodes.
    fn walk<const REVERSE: bool>(&self, node: NodeId) -> impl Iterator<Item = TaggedChild> + '_ {
        let mut children = self.children(node);
        let mut stack: [&[TaggedChild]; 64] = [&[]; 64];
        let mut depth = 0usize;
        let mut spill = Vec::new();
        iter::from_fn(move || {
            if children.is_empty() {
                children = if let Some(rest) = spill.pop() {
                    rest
                } else {
                    depth = depth.checked_sub(1)?;
                    stack[depth]
                };
            }
            let (&child, rest) = if REVERSE {
                children.split_last()?
            } else {
                children.split_first()?
            };
            children = rest;
            if let Some(id) = child.node() {
                if !rest.is_empty() {
                    if depth < stack.len() {
                        stack[depth] = rest;
                        depth += 1;
                    } else {
                        spill.push(rest);
                    }
                }
                children = self.children(id);
            }
            Some(child)
        })
    }

    fn skipped_run(&self, id: TokenId) -> Option<NodeId> {
        let t = &self.tokens[id.index()];
        if t.leading_start != t.trailing_start
            && self.trivia[t.leading_start as usize].kind == TriviaKind::SkippedTokensTrivia
        {
            self.structure(t.leading_start)
        } else {
            None
        }
    }

    /// Depth-first preorder excluding `node`. Structured mode enters skipped
    /// runs before emitting their owning tokens.
    pub fn descendant_nodes_and_tokens(
        &self,
        node: NodeId,
        structured: bool,
    ) -> impl Iterator<Item = TaggedChild> + '_ {
        let structured = structured && self.nodes[node.index()].contains_recovery;
        self.walk::<false>(node).flat_map(move |child| {
            // Skipped runs contain only tokens and precede their owner.
            let run = child
                .token()
                .filter(|_| structured)
                .and_then(|t| self.skipped_run(t));
            run.into_iter()
                .flat_map(|n| iter::once(n.into()).chain(self.children(n).iter().copied()))
                .chain([child])
        })
    }
    pub fn descendant_nodes(
        &self,
        node: NodeId,
        structured: bool,
    ) -> impl Iterator<Item = NodeId> + '_ {
        let structured = structured && self.nodes[node.index()].contains_recovery;
        self.walk::<false>(node).filter_map(move |child| {
            child.node().or_else(|| {
                if structured {
                    self.skipped_run(child.token()?)
                } else {
                    None
                }
            })
        })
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
        let structured = structured && self.nodes[node.index()].contains_recovery;
        self.walk::<false>(node)
            .filter_map(TaggedChild::token)
            .flat_map(move |id| {
                let run = if structured {
                    self.skipped_run(id)
                } else {
                    None
                };
                let (wrapper, rest) = self.token_trivia(id).split_at(usize::from(run.is_some()));
                wrapper
                    .iter()
                    .chain(run.into_iter().flat_map(|n| {
                        self.children(n)
                            .iter()
                            .flat_map(|c| self.token_trivia(c.token().unwrap()))
                    }))
                    .chain(rest)
            })
    }

    fn token_trivia(&self, id: TokenId) -> &[Trivia] {
        &self.trivia[self.tokens[id.index()].leading_start as usize..self.trivia_end(id.index())]
    }

    pub fn diagnostics(&self) -> impl ExactSizeIterator<Item = &Diagnostic> {
        self.diagnostics.iter()
    }

    /// Reconstruct through the actual tokens and trivia, not a source slice.
    pub fn to_full_string(&self, node: NodeId, source: &str) -> String {
        let mut text = String::with_capacity(self.nodes[node.index()].full_span.length as usize);
        self.write_full_text(node, source, &mut text);
        text
    }

    /// Append the node's tokens and trivia to a reusable output buffer.
    pub fn write_full_text(&self, node: NodeId, source: &str, text: &mut String) {
        let n = &self.nodes[node.index()];
        if n.full_span.length == 0 {
            return;
        }
        text.reserve(n.full_span.length as usize);
        if n.contains_recovery {
            for id in self.descendant_tokens(node, true) {
                self.write_token::<true>(id.index(), source, text);
            }
        } else {
            // Without recovery, accepted tokens are contiguous in storage.
            let range = if Some(node) == self.root() {
                0..self.tokens.len()
            } else {
                self.edge_token(node, true).index()..self.edge_token(node, false).index() + 1
            };
            for i in range {
                self.write_token::<false>(i, source, text);
            }
        }
    }

    fn write_token<const RECOVERY: bool>(&self, i: usize, source: &str, text: &mut String) {
        let token = &self.tokens[i];
        let end = self.trivia_end(i);
        if token.leading_start as usize == end {
            text.push_str(token.span.text(source));
            return;
        }
        let split = token.trailing_start as usize;
        for v in &self.trivia[token.leading_start as usize..split] {
            if !RECOVERY || v.kind != TriviaKind::SkippedTokensTrivia {
                text.push_str(v.span.text(source));
            }
        }
        text.push_str(token.span.text(source));
        for v in &self.trivia[split..end] {
            text.push_str(v.span.text(source));
        }
    }

    pub fn full_span(&self, child: TaggedChild) -> TextSpan {
        if let Some(n) = child.node() {
            self.nodes[n.index()].full_span
        } else {
            self.token_full_span(child.token().unwrap())
        }
    }

    // A nonempty node always has a nonempty leaf on each edge.
    pub(crate) fn edge_token(&self, mut id: NodeId, first: bool) -> TokenId {
        loop {
            let children = self.children(id);
            let nonempty = |c: &&TaggedChild| {
                if let Some(n) = c.node() {
                    self.nodes[n.index()].full_span.length != 0
                } else {
                    let t = c.token().unwrap();
                    self.tokens[t.index()].span.length != 0 || self.token_full_span(t).length != 0
                }
            };
            let child = if first {
                children.iter().find(nonempty)
            } else {
                children.iter().rfind(nonempty)
            }
            .unwrap();
            if let Some(t) = child.token() {
                return t;
            }
            id = child.node().unwrap();
        }
    }

    /// Exclude outer trivia, ignoring missing and other zero-full-width leaves.
    pub fn trimmed_span(&self, node: NodeId) -> TextSpan {
        let full = self.nodes[node.index()].full_span;
        if full.length == 0 || self.trivia.is_empty() {
            return full;
        }
        let first = self.edge_token(node, true);
        let last = self.edge_token(node, false);
        TextSpan::bounds(
            self.tokens[first.index()].span.start,
            self.tokens[last.index()].span.end(),
        )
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
            if let Some(t) = self.children(node).last()?.token() {
                return Some(t);
            }
            return self.walk::<true>(node).find_map(TaggedChild::token);
        }
        // Skipped tokens can overlap their owner or straddle missing tokens.
        // Otherwise token ends are sorted and only the preceding token can
        // own the position as trailing trivia.
        if self.skipped.is_empty() {
            let i = self.tokens.partition_point(|t| t.span.end() <= position);
            if i != 0 && position < self.tokens.get(i)?.span.start {
                let prev = TokenId::new((i - 1) as u32)?;
                if position < self.token_full_span(prev).end() {
                    return Some(prev);
                }
            }
            return TokenId::new(i as u32);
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
