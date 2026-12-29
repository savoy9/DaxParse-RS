//! Clean expressions in delimited slots occupy contiguous postorder node
//! and child ranges. A failed proof leaves the relexed stream ready for run().
use super::*;
use crate::lexer::{replace, shift_nodes};

enum Change {
    Literal(K),
    Argument,
    Wrap(u32),
}

pub(super) struct Site {
    change: Change,
    root: NodeId,
    first: usize,
    end: usize,
    trimmed: TextSpan,
    delta: i32,
}

impl Site {
    pub(super) fn find(tree: &ParseArena, edits: &[TextEdit<'_>]) -> Option<Self> {
        let (span, change, delta) = match edits {
            [edit] => (
                edit.span,
                Change::Argument,
                edit.replacement.len() as i32 - edit.span.length as i32,
            ),
            [a, b]
                if a.span.length == 0
                    && b.span.length == 0
                    && a.replacement.ends_with('(')
                    && b.replacement == ")" =>
            {
                (
                    TextSpan::bounds(a.span.start, b.span.start),
                    Change::Wrap(a.replacement.len() as u32),
                    a.replacement.len() as i32 + 1,
                )
            }
            _ => return None,
        };
        let first = tree.tokens.partition_point(|t| t.span.end() <= span.start);
        let token = tree.tokens.get(first)?;
        let owner = tree.token_parents[first]?;
        if matches!(change, Change::Argument)
            && token.kind.is_literal()
            && span.start >= token.span.start
            && span.end() <= token.span.end()
        {
            return Some(Self {
                change: Change::Literal(token.kind),
                root: owner,
                first,
                end: first + 1,
                trimmed: token.span,
                delta,
            });
        }
        // Whole argument substitutions cannot change precedence outside the
        // slot. Wrapping is also safe at the two unambiguous top-level sites.
        if token.span.start != span.start || span.length == 0 {
            return None;
        }
        for root in tree.ancestors_and_self(owner) {
            let node = tree.nodes[root.index()];
            let parent = tree.nodes[node.parent?.index()].kind;
            if node.full_span.start > span.start || node.full_span.end() < span.end() {
                continue;
            }
            if parent != N::Argument
                && !(matches!(change, Change::Wrap(_))
                    && matches!(parent, N::ExpressionCompilationUnit | N::EvaluateStatement))
            {
                continue;
            }
            if tree.trimmed_span(root) != span {
                return None;
            }
            // EVALUATE's optional clauses are not expression slots.
            if parent == N::EvaluateStatement && tree.children(node.parent?)[1].node() != Some(root)
            {
                return None;
            }
            let end = tree
                .tokens
                .partition_point(|t| t.span.end() <= span.end())
                .min(tree.tokens.len() - 1);
            return Some(Self {
                change,
                root,
                first,
                end,
                trimmed: span,
                delta,
            });
        }
        None
    }

    pub(super) fn apply(&self, tree: &mut ParseArena, out: &str, options: ParseOptions) -> bool {
        let token_delta = tree.tokens.len() as i32 - tree.token_parents.len() as i32;
        let Some(end) = self.end.checked_add_signed(token_delta as isize) else {
            return false;
        };
        let Some(tokens) = tree.tokens.get(self.first..end).filter(|s| !s.is_empty()) else {
            return false;
        };
        let new_end = self.trimmed.end().wrapping_add_signed(self.delta);
        if tokens[0].span.start != self.trimmed.start
            || tokens.last().unwrap().span.end() != new_end
        {
            return false;
        }
        if let Change::Literal(kind) = self.change {
            // Visual-axis labels only admit specific literal kinds.
            if tokens.len() != 1
                || !tokens[0].kind.is_literal()
                || (tokens[0].kind != kind
                    && tree.nodes[self.root.index()]
                        .parent
                        .is_some_and(|id| tree.nodes[id.index()].kind == N::VisualAxisClause))
            {
                return false;
            }
            if self.delta != 0 {
                shift_nodes(
                    &mut tree.nodes[self.root.index()..],
                    self.trimmed.end(),
                    self.delta,
                );
            }
            return true;
        }
        let mut start = self.root;
        while let Some(child) = tree.children(start).iter().find_map(|c| c.node()) {
            start = child;
        }
        let nodes = start.index()..self.root.index() + 1;
        let children = tree.nodes[nodes.start].first_child as usize
            ..tree.nodes[nodes.end].first_child as usize;
        let mut full = tree.nodes[self.root.index()].full_span;
        full.length = full.length.wrapping_add_signed(self.delta);
        let mut fragment = tree
            .workspace
            .as_mut()
            .unwrap()
            .fragment
            .take()
            .unwrap_or_default();
        // Ancestor count is an upper bound on open productions, including
        // lambda, VAR and power nesting. Never relax the caller's depth limit.
        let budget = options
            .max_depth
            .saturating_sub(tree.ancestors(self.root).count() as i32);
        let valid = match self.change {
            Change::Argument => {
                let root = parse_into(
                    full.text(out),
                    ParseOptions {
                        max_depth: budget,
                        ..Default::default()
                    },
                    &mut fragment,
                );
                let clean = fragment.diagnostics.is_empty()
                    && !fragment.workspace.as_ref().unwrap().split_decimal
                    && !fragment.nodes[root.index()].contains_recovery
                    && fragment.tokens.len() == tokens.len() + 1
                    && fragment.nodes[root.index() - 1].full_span.length == full.length;
                if clean {
                    fragment.nodes.pop();
                    fragment.children.truncate(fragment.children.len() - 2);
                    for n in &mut fragment.nodes {
                        n.full_span.start += full.start;
                    }
                    for child in &mut fragment.children {
                        *child = offset(*child, nodes.start, self.first);
                    }
                }
                clean
            }
            Change::Wrap(prefix) => {
                if token_delta != 3
                    || tokens[0].kind != K::IdentifierToken
                    || tokens[0].span.length + 1 != prefix
                    || tokens[1].kind != K::OpenParenToken
                    || tokens.last().unwrap().kind != K::CloseParenToken
                {
                    false
                } else {
                    fragment.clear();
                    let inner = &tree.nodes[nodes.clone()];
                    let depth = inner
                        .iter()
                        .filter(|n| {
                            matches!(
                                n.kind,
                                N::ArgumentList
                                    | N::ParenthesizedExpression
                                    | N::TableConstructorExpression
                                    | N::RowConstructorExpression
                                    | N::VariableExpression
                                    | N::PrefixUnaryExpression
                                    | N::BinaryExpression
                            )
                        })
                        .count() as i32;
                    if depth < budget {
                        self.wrap(tree, &mut fragment, start, full, prefix);
                    }
                    depth < budget
                }
            }
            Change::Literal(_) => unreachable!(),
        };
        if valid {
            let next = nodes.start + fragment.nodes.len();
            let node_delta = next as i32 - nodes.end as i32;
            let child_delta = fragment.children.len() as i32 - children.len() as i32;
            for n in &mut fragment.nodes {
                n.first_child += children.start as u32;
            }
            replace(&mut tree.nodes, nodes.start, nodes.end, &fragment.nodes);
            replace(
                &mut tree.children,
                children.start,
                children.end,
                &fragment.children,
            );
            let tail = &mut tree.nodes[next..];
            shift_nodes(tail, self.trimmed.end(), self.delta);
            for n in tail {
                n.first_child = n.first_child.wrapping_add_signed(child_delta);
            }
            // Ancestors can also own unchanged prefix tokens/nodes. Re-link
            // their direct children, not just the records that moved.
            tree.token_parents.resize(tree.tokens.len(), None);
            for i in nodes.start..tree.nodes.len() {
                let parent = NodeId::new(i as u32);
                let lo = tree.nodes[i].first_child as usize;
                let hi = tree
                    .nodes
                    .get(i + 1)
                    .map_or(tree.children.len(), |n| n.first_child as usize);
                for child in &mut tree.children[lo..hi] {
                    if let Some(mut n) = child.node() {
                        if i >= next && n.index() >= self.root.index() {
                            n = NodeId::new((n.index() as u32).wrapping_add_signed(node_delta))
                                .unwrap();
                            *child = n.into();
                        }
                        tree.nodes[n.index()].parent = parent;
                    } else {
                        let mut t = child.token().unwrap();
                        if i >= next && t.index() >= self.end {
                            t = TokenId::new((t.index() as u32).wrapping_add_signed(token_delta))
                                .unwrap();
                            *child = t.into();
                        }
                        tree.token_parents[t.index()] = parent;
                    }
                }
            }
        }
        tree.workspace.as_mut().unwrap().fragment = Some(fragment);
        valid
    }

    fn wrap(
        &self,
        tree: &ParseArena,
        f: &mut ParseArena,
        start: NodeId,
        full: TextSpan,
        prefix: u32,
    ) {
        let token = |i: usize| TaggedChild::from(TokenId::new(i as u32).unwrap());
        let node = |i: usize| TaggedChild::from(NodeId::new(i as u32).unwrap());
        let mut item = tree.nodes[start.index()];
        item.kind = N::IdentifierName;
        item.first_child = 0;
        let open = self.trimmed.start + prefix - 1;
        item.full_span = TextSpan::bounds(full.start, open);
        f.nodes.push(item);
        f.children.push(token(self.first));
        let base = tree.nodes[start.index()].first_child;
        for &n in &tree.nodes[start.index()..=self.root.index()] {
            let mut inner = n;
            inner.first_child = n.first_child - base + 1;
            // Outer leading and trailing trivia now belong to the new
            // identifier and close token, not the old expression's edges.
            inner.full_span = TextSpan::bounds(
                n.full_span.start.max(self.trimmed.start) + prefix,
                n.full_span.end().min(self.trimmed.end()) + prefix,
            );
            f.nodes.push(inner);
        }
        let last = self.root.index() + 1;
        let end = tree.nodes[last].first_child as usize;
        f.children.extend(
            tree.children[base as usize..end]
                .iter()
                .map(|&c| offset(c, 1, 2)),
        );
        item.kind = N::Argument;
        item.full_span = f.nodes.last().unwrap().full_span;
        item.first_child = f.children.len() as u32;
        f.nodes.push(item);
        f.children.push(node(last));
        item.kind = N::ArgumentList;
        item.full_span = TextSpan::bounds(open, full.end());
        item.first_child += 1;
        f.nodes.push(item);
        f.children
            .extend([token(self.first + 1), node(last + 1), token(self.end + 2)]);
        item.kind = N::CallExpression;
        item.full_span = full;
        item.first_child += 3;
        f.nodes.push(item);
        f.children.extend([node(start.index()), node(last + 2)]);
    }
}

fn offset(child: TaggedChild, nodes: usize, tokens: usize) -> TaggedChild {
    if let Some(n) = child.node() {
        NodeId::new((n.index() + nodes) as u32).unwrap().into()
    } else {
        TokenId::new((child.token().unwrap().index() + tokens) as u32)
            .unwrap()
            .into()
    }
}
