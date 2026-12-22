//! Private resumable cursors shared by PyO3 and wasm-bindgen. No borrowed memory
//! crosses a call, and no sibling list is copied to resume a traversal.
use dax_core::{NodeId, NodeKind as N, ParseArena, TaggedChild, TokenId};

pub fn node(id: u32) -> NodeId {
    NodeId::new(id - 1).unwrap()
}

pub fn token(id: u32) -> TokenId {
    TokenId::new(id - 1).unwrap()
}

pub fn node_key(id: NodeId) -> u32 {
    id.index() as u32 + 1
}
pub fn token_key(id: TokenId) -> u32 {
    id.index() as u32 + 1
}

pub struct Cursor {
    next: Option<NodeId>,
    stack: Vec<(NodeId, usize)>,
    mode: u32,
    kind: u32,
    name: Option<String>,
}

pub const WALK: u32 = 0;
pub const ANCESTORS: u32 = 1;
pub const CHILDREN: u32 = 2;
pub const TOKENS: u32 = 3;

impl Cursor {
    pub fn new(
        tree: &ParseArena,
        start: NodeId,
        mode: u32,
        kind: u32,
        name: Option<String>,
    ) -> Self {
        let next = match mode {
            WALK => Some(start),
            ANCESTORS => tree.nodes[start.index()].parent,
            _ => None,
        };
        let mut stack = Vec::new();
        if matches!(mode, CHILDREN | TOKENS) {
            stack.push((start, 0));
        }
        Self {
            next,
            stack,
            mode,
            kind,
            name,
        }
    }

    fn step(&mut self, tree: &ParseArena) -> Option<TaggedChild> {
        if let Some(id) = self.next.take() {
            return Some(id.into());
        }
        while let Some((parent, i)) = self.stack.last_mut() {
            if let Some(child) = tree.children(*parent).get(*i) {
                *i += 1;
                return Some(*child);
            }
            self.stack.pop();
        }
        None
    }

    pub fn advance(&mut self, tree: &ParseArena, source: &str) -> u32 {
        while let Some(c) = self.step(tree) {
            let Some(id) = c.node() else {
                if self.mode == TOKENS {
                    return token_key(c.token().unwrap());
                }
                continue;
            };
            let n = tree.nodes[id.index()];
            match self.mode {
                ANCESTORS => self.next = n.parent,
                WALK | TOKENS => self.stack.push((id, 0)),
                _ => {}
            }
            if self.mode == TOKENS {
                continue;
            }
            let matches = match self.kind {
                0 => true,
                1 => matches!(
                    n.kind,
                    N::IdentifierName
                        | N::BracketedName
                        | N::QuotedName
                        | N::DottedName
                        | N::QualifiedName
                ),
                k => n.kind as u32 == k,
            };
            if matches
                && self.name.as_ref().is_none_or(|name| {
                    let target = tree.callee(id).unwrap_or(id);
                    tree.decoded_name(target, source)
                        .is_some_and(|v| v.eq_ignore_ascii_case(name))
                })
            {
                return node_key(id);
            }
        }
        0
    }
}
