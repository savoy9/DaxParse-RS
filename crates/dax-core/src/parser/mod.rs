//! Bottom-up CST builder. A production replaces its suffix of `parts` with one
//! node. Only accepted tokens advance `position`; skipped runs are committed
//! as the next accepted token's first leading trivia.
use crate::{
    DiagCode as D, Diagnostic, DiagnosticOwner as Owner, LexOptions, Node, NodeId, NodeKind as N,
    ParseArena, SourceKind, TaggedChild, TextSpan, Token, TokenId, TokenKind as K, TokenState,
    Trivia, TriviaKind as T, lex_into,
};
use alloc::vec::Vec;
use core::mem;
use expressions::Frame;

mod expressions;
mod recovery;
mod roots;
mod udf;

#[derive(Clone, Copy, Debug)]
pub struct ParseOptions {
    pub source_kind: SourceKind,
    pub allow_leading_equals: bool,
    pub max_depth: i32,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            source_kind: SourceKind::Expression,
            allow_leading_equals: false,
            max_depth: crate::MAX_NESTING_DEPTH as i32,
        }
    }
}

pub fn parse(source: &str, options: ParseOptions) -> ParseArena {
    let mut tree = ParseArena::default();
    parse_into(source, options, &mut tree);
    tree
}

/// Replace the tree, retaining both lexer and parser buffers for reuse.
/// Uses the reference parser's fixed, default lexical limits.
pub fn parse_into(source: &str, options: ParseOptions, tree: &mut ParseArena) -> NodeId {
    tree.clear();
    let mut work = tree.workspace.take().unwrap_or_default();
    lex_into(source, LexOptions::default(), &mut work.input);
    let eof = work.input.tokens.len() - 1;
    let terminal = eof > 0 && work.input.tokens[eof - 1].state == TokenState::TerminalRecovery;
    let mut p = Parser {
        source,
        options,
        tree,
        work: &mut work,
        eof,
        logical_eof: eof - usize::from(terminal),
        index: 0,
        lex_diag: 0,
        position: 0,
        last_end: None,
        depth: 0,
        parens: 0,
        braces: 0,
        lists: 0,
        defining: false,
        visual: Visual::None,
        resync: Resync::Root,
        suppress: false,
    };
    let root = p.root();
    assert_eq!(
        (p.depth, p.parens, p.braces, p.lists),
        (0, 0, 0, 0),
        "unbalanced parser production"
    );
    debug_assert_eq!(p.lex_diag, p.work.input.diagnostics.len());
    debug_assert_eq!(p.position as usize, source.len());
    debug_assert_eq!(p.work.parts.as_slice(), &[root.into()]);
    p.work.parts.clear();
    p.collect_diagnostics(root);
    work.input.clear();
    tree.workspace = Some(work);
    root
}

#[derive(Default, Debug)]
pub(crate) struct Workspace {
    input: ParseArena,
    parts: Vec<TaggedChild>,
    frames: Vec<Frame>,
    skipped: Vec<TaggedChild>,
    runs: Vec<Diagnostic>,
    events: Vec<(Owner, Diagnostic, usize)>,
    walk: Vec<Owner>,
    ranks: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resync {
    Root,
    List,
    Parenthesized,
    VarBlock,
    Parameters,
    Definition,
    Statement,
    ClauseList,
    Shape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visual {
    None,
    Items,
    Order,
}

struct Parser<'a> {
    source: &'a str,
    options: ParseOptions,
    tree: &'a mut ParseArena,
    work: &'a mut Workspace,
    eof: usize,
    logical_eof: usize,
    index: usize,
    lex_diag: usize,
    position: u32,
    last_end: Option<u32>,
    depth: i32,
    parens: u32,
    braces: u32,
    lists: u32,
    defining: bool,
    visual: Visual,
    resync: Resync,
    suppress: bool,
}

impl N {
    pub fn is_recovery(self) -> bool {
        matches!(
            self,
            N::SkippedTokens | N::MissingExpression | N::UnknownStatement
        )
    }
}

impl Parser<'_> {
    fn peek(&self, n: usize) -> K {
        if self.index + n >= self.logical_eof {
            K::EndOfFileToken
        } else {
            self.work.input.tokens[self.index + n].kind
        }
    }
    fn kind(&self) -> K {
        self.peek(0)
    }
    fn span(&self) -> TextSpan {
        self.work.input.tokens[self.index].span
    }
    fn text(&self) -> &str {
        self.span().text(self.source)
    }
    fn contextual(&self, word: &str) -> bool {
        self.kind() == K::IdentifierToken && self.text().eq_ignore_ascii_case(word)
    }
    fn adjacent(&self) -> bool {
        self.span().end() == self.work.input.tokens[self.index + 1].span.start
    }
    fn insertion(&self) -> TextSpan {
        let start = if self.index == self.eof {
            self.last_end.unwrap_or(self.span().start)
        } else {
            self.span().start
        };
        TextSpan { start, length: 0 }
    }
    fn mark(&self) -> usize {
        self.work.parts.len()
    }

    fn finish(&mut self, mark: usize, kind: N) -> NodeId {
        let id = NodeId::new(self.tree.nodes.len() as u32).expect("node ID overflow");
        let mut node = Node {
            kind,
            parent: None,
            first_child: self.tree.children.len() as u32,
            full_span: TextSpan {
                start: self.position,
                length: 0,
            },
            contains_recovery: kind.is_recovery(),
            contains_diagnostics: false,
        };
        for (i, &child) in self.work.parts[mark..].iter().enumerate() {
            let span = if let Some(n) = child.node() {
                let item = &mut self.tree.nodes[n.index()];
                item.parent = Some(id);
                node.contains_recovery |= item.contains_recovery;
                node.contains_diagnostics |= item.contains_diagnostics;
                item.full_span
            } else {
                let t = child.token().unwrap();
                self.tree.token_parents[t.index()] = Some(id);
                let item = self.tree.tokens[t.index()];
                node.contains_diagnostics |= item.contains_diagnostics;
                node.contains_recovery |= item.kind == K::BadToken
                    || item.state == TokenState::Missing
                    || self
                        .tree
                        .trivia(t)
                        .0
                        .first()
                        .is_some_and(|v| v.kind == T::SkippedTokensTrivia);
                self.tree.token_full_span(t)
            };
            if i == 0 {
                node.full_span.start = span.start;
            }
            node.full_span.length = span.end() - node.full_span.start;
        }
        self.tree.children.extend(self.work.parts.drain(mark..));
        self.tree.nodes.push(node);
        self.work.parts.push(id.into());
        id
    }

    fn diagnose(&mut self, owner: Owner, code: D, span: TextSpan) {
        match owner {
            Owner::Node(n) => self.tree.nodes[n.index()].contains_diagnostics = true,
            Owner::Token(t) => {
                let token = &mut self.tree.tokens[t.index()];
                token.owns_diagnostics = true;
                token.contains_diagnostics = true;
            }
            Owner::Trivia(_) => {}
        }
        self.work.events.push((
            owner,
            Diagnostic {
                code,
                span,
                severity: code.severity(),
            },
            self.work.events.len(),
        ));
    }

    fn push_token(&mut self, token: Token) -> TokenId {
        let id = TokenId::new(self.tree.tokens.len() as u32).expect("token ID overflow");
        self.tree.tokens.push(token);
        self.tree.token_parents.push(None);
        id
    }

    fn copy_token(&mut self, accepted: bool) -> TokenId {
        let mut token = self.work.input.tokens[self.index];
        let start = self.tree.trivia.len() as u32;
        if accepted && !self.work.skipped.is_empty() {
            let mark = self.mark();
            self.work.parts.append(&mut self.work.skipped);
            let structure = self.finish(mark, N::SkippedTokens);
            self.work.parts.pop();
            let node = self.tree.nodes[structure.index()];
            let owns = !self.work.runs.is_empty();
            let contains = owns || node.contains_diagnostics;
            self.tree.skipped.push((start, structure));
            self.tree.trivia.push(Trivia {
                span: node.full_span,
                kind: T::SkippedTokensTrivia,
                terminated: true,
                owns_diagnostics: owns,
                contains_diagnostics: contains,
            });
            token.contains_diagnostics |= contains;
            for d in self.work.runs.drain(..) {
                self.work
                    .events
                    .push((Owner::Trivia(start), d, self.work.events.len()));
            }
        }
        let id = TokenId::new(self.index as u32).unwrap();
        let (leading, trailing) = self.work.input.trivia(id);
        let base = self.tree.trivia.len() as u32;
        token.leading_start = start;
        // A refused power RHS or lambda can skip the physical EOF itself.
        // Its trivia must only be copied once, on the accepted EOF.
        if !accepted && self.index == self.eof {
            token.span.start = self.position;
            token.trailing_start = base;
            token.contains_diagnostics = false;
            return self.push_token(token);
        }
        self.tree.trivia.extend_from_slice(leading);
        token.trailing_start = self.tree.trivia.len() as u32;
        self.tree.trivia.extend_from_slice(trailing);
        let first = self.work.input.tokens[self.index].leading_start;
        let end = first + (leading.len() + trailing.len()) as u32;
        let out = self.push_token(token);
        while let Some(&owner) = self.work.input.diagnostic_owners.get(self.lex_diag) {
            let mapped = match owner {
                Owner::Trivia(i) if i < end => Owner::Trivia(base + (i - first)),
                Owner::Token(t) if t == id => Owner::Token(out),
                _ => break,
            };
            let d = self.work.input.diagnostics[self.lex_diag];
            self.work.events.push((mapped, d, self.work.events.len()));
            self.lex_diag += 1;
        }
        self.index = (self.index + 1).min(self.eof);
        out
    }

    fn eat(&mut self) -> TokenId {
        self.last_end = Some(self.span().end());
        let token = self.copy_token(true);
        self.position = self.tree.token_full_span(token).end();
        self.work.parts.push(token.into());
        self.suppress = false;
        token
    }
    fn eat_if(&mut self, kind: K) -> bool {
        if self.kind() != kind {
            return false;
        }
        self.eat();
        true
    }
    fn missing_token(&mut self, kind: K, diagnostic: Option<(D, TextSpan)>) {
        let start = self.tree.trivia.len() as u32;
        let t = self.push_token(Token {
            kind,
            state: TokenState::Missing,
            span: TextSpan {
                start: self.position,
                length: 0,
            },
            leading_start: start,
            trailing_start: start,
            owns_diagnostics: false,
            contains_diagnostics: false,
        });
        self.work.parts.push(t.into());
        if let Some((code, span)) = diagnostic {
            self.diagnose(Owner::Token(t), code, span);
        }
    }
    fn expect(&mut self, kind: K, code: D) {
        if !self.eat_if(kind) {
            self.missing_token(kind, Some((code, self.insertion())));
        }
    }
    fn missing_expr(&mut self) {
        let node = self.finish(self.mark(), N::MissingExpression);
        if !mem::take(&mut self.suppress) {
            self.diagnose(Owner::Node(node), D::ExpressionExpected, self.insertion());
        }
    }

    // Order equal starts by preorder of the owning element, not creation
    // order (children are built before parents). The final key preserves
    // insertion order on the same owner without allocating a stable sort.
    fn collect_diagnostics(&mut self, root: NodeId) {
        let w = &mut self.work;
        let tree = &mut self.tree;
        if w.events.len() > 1 {
            let nodes = tree.nodes.len();
            let tokens = tree.tokens.len();
            let slot = |o: Owner| match o {
                Owner::Node(n) => n.index(),
                Owner::Token(t) => nodes + t.index(),
                Owner::Trivia(i) => nodes + tokens + i as usize,
            };
            w.ranks.resize(nodes + tokens + tree.trivia.len(), 0);
            w.walk.push(Owner::Node(root));
            let mut rank = 0;
            while let Some(owner) = w.walk.pop() {
                w.ranks[slot(owner)] = rank;
                rank += 1;
                match owner {
                    Owner::Node(n) => {
                        for c in tree.children(n).iter().rev() {
                            if let Some(node) = c.node() {
                                if tree.nodes[node.index()].contains_diagnostics {
                                    w.walk.push(Owner::Node(node));
                                }
                            } else if let Some(t) = c.token()
                                && tree.tokens[t.index()].contains_diagnostics
                            {
                                w.walk.push(Owner::Token(t));
                            }
                        }
                    }
                    Owner::Token(t) => {
                        let token = tree.tokens[t.index()];
                        let end = token.trailing_start + tree.trivia(t).1.len() as u32;
                        for i in (token.leading_start..end).rev() {
                            if tree.trivia[i as usize].contains_diagnostics {
                                w.walk.push(Owner::Trivia(i));
                            }
                        }
                    }
                    Owner::Trivia(i) => {
                        if let Some(n) = tree.structure(i) {
                            w.walk.push(Owner::Node(n));
                        }
                    }
                }
            }
            w.events
                .sort_unstable_by_key(|&(o, d, i)| (d.span.start, w.ranks[slot(o)], i));
        }
        for (owner, d, _) in w.events.drain(..) {
            tree.diagnostics.push(d);
            tree.diagnostic_owners.push(owner);
        }
    }
}
