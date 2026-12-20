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

/// Lex directly into the tree, retaining parser and recovery buffers for reuse.
/// Uses the reference parser's fixed, default lexical limits.
pub fn parse_into(source: &str, options: ParseOptions, tree: &mut ParseArena) -> NodeId {
    run::<true>(source, options, tree)
}

/// Replace the arena with just the ordered diagnostics, retaining scratch buffers.
/// Unlike [`parse_into`], this builds no tree and records no diagnostic owners.
pub fn validate_into(source: &str, options: ParseOptions, arena: &mut ParseArena) {
    run::<false>(source, options, arena);
}

fn run<const CST: bool>(source: &str, options: ParseOptions, tree: &mut ParseArena) -> NodeId {
    lex_into(source, LexOptions::default(), tree);
    if CST {
        tree.reserve_parse();
        tree.token_parents.resize(tree.tokens.len(), None);
    }
    let mut work = tree.workspace.take().unwrap_or_default();
    let eof = tree.tokens.len() - 1;
    let terminal = eof > 0 && tree.tokens[eof - 1].state == TokenState::TerminalRecovery;
    let mut p = Parser::<CST> {
        source,
        options,
        tree,
        work: &mut work,
        eof,
        logical_eof: eof - usize::from(terminal),
        index: 0,
        recovery_start: None,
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
    debug_assert_eq!(p.lex_diag, p.tree.diagnostics.len());
    if CST {
        debug_assert_eq!(p.position as usize, source.len());
        debug_assert_eq!(p.work.parts.as_slice(), &[root.into()]);
        p.work.parts.clear();
        p.work.input.tokens.clear();
        p.work.input.trivia.clear();
    } else {
        p.tree.tokens.clear();
        p.tree.trivia.clear();
    }
    if !p.work.events.is_empty() {
        p.collect_diagnostics(root);
    }
    tree.workspace = Some(work);
    root
}

#[derive(Default, Debug)]
struct RecoveryInput {
    tokens: Vec<Token>,
    trivia: Vec<Trivia>,
}

#[derive(Default, Debug)]
pub(crate) struct Workspace {
    input: RecoveryInput,
    parts: Vec<TaggedChild>,
    frames: Vec<Frame>,
    skipped: Vec<TaggedChild>,
    runs: Vec<Diagnostic>,
    pending: Vec<Diagnostic>,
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

struct Parser<'a, const CST: bool> {
    source: &'a str,
    options: ParseOptions,
    tree: &'a mut ParseArena,
    work: &'a mut Workspace,
    eof: usize,
    logical_eof: usize,
    index: usize,
    recovery_start: Option<usize>,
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

// Every production covers a contiguous suffix of accepted input, including
// leading and trailing trivia. Missing children consume no bytes.
#[derive(Clone, Copy, Debug)]
struct Mark {
    parts: u32,
    position: u32,
}

impl N {
    pub fn is_recovery(self) -> bool {
        matches!(
            self,
            N::SkippedTokens | N::MissingExpression | N::UnknownStatement
        )
    }
}

impl ParseArena {
    // Inlining lets fixed-size slices reduce to direct child stores and links.
    #[inline(always)]
    fn append_node(&mut self, kind: N, full_span: TextSpan, children: &[TaggedChild]) -> NodeId {
        let id = NodeId::new(self.nodes.len() as u32).expect("node ID overflow");
        let mut node = Node {
            kind,
            parent: None,
            first_child: self.children.len() as u32,
            full_span,
            contains_recovery: kind.is_recovery(),
            contains_diagnostics: false,
        };
        for &child in children {
            if let Some(n) = child.node() {
                let item = &mut self.nodes[n.index()];
                item.parent = Some(id);
                node.contains_recovery |= item.contains_recovery;
                node.contains_diagnostics |= item.contains_diagnostics;
            } else {
                let i = child.token().unwrap().index();
                // Until attachment this slot holds the leading skipped structure,
                // if any. No extra token field or trivia lookup is needed.
                let has_skipped = self.token_parents[i].replace(id).is_some();
                let item = &self.tokens[i];
                node.contains_diagnostics |= item.contains_diagnostics;
                node.contains_recovery |=
                    has_skipped || item.kind == K::BadToken || item.state == TokenState::Missing;
            }
        }
        self.children.extend_from_slice(children);
        self.nodes.push(node);
        id
    }
}

impl<const CST: bool> Parser<'_, CST> {
    // Positions saved by productions and lexer diagnostic owners stay absolute,
    // even when the remaining input moves out of the tree.
    fn input_token(&self, index: usize) -> &Token {
        if CST && let Some(start) = self.recovery_start {
            &self.work.input.tokens[index - start]
        } else {
            &self.tree.tokens[index]
        }
    }

    #[inline(always)]
    fn peek(&self, n: usize) -> K {
        if self.index + n >= self.logical_eof {
            K::EndOfFileToken
        } else {
            self.input_token(self.index + n).kind
        }
    }
    #[inline(always)]
    fn kind(&self) -> K {
        self.peek(0)
    }
    fn span(&self) -> TextSpan {
        self.input_token(self.index).span
    }
    fn text(&self) -> &str {
        self.span().text(self.source)
    }
    fn contextual(&self, word: &str) -> bool {
        self.kind() == K::IdentifierToken && self.text().eq_ignore_ascii_case(word)
    }
    fn adjacent(&self) -> bool {
        self.span().end() == self.input_token(self.index + 1).span.start
    }
    fn insertion(&self) -> TextSpan {
        let start = if self.index == self.eof {
            self.last_end.unwrap_or(self.span().start)
        } else {
            self.span().start
        };
        TextSpan { start, length: 0 }
    }
    fn mark(&self) -> Mark {
        Mark {
            parts: if CST {
                self.work.parts.len()
            } else {
                self.work.events.len()
            } as u32,
            position: self.position,
        }
    }

    fn finish(&mut self, mark: Mark, kind: N) -> NodeId {
        if !CST {
            // Validation handles count descendant events. An owner diagnosed
            // at reduction time sorts before that suffix in preorder.
            return NodeId::new(self.work.events.len() as u32 - mark.parts).unwrap();
        }
        let parts = mark.parts as usize;
        let span = TextSpan::bounds(mark.position, self.position);
        let id = self.tree.append_node(kind, span, &self.work.parts[parts..]);
        self.work.parts.truncate(parts);
        self.work.parts.push(id.into());
        id
    }

    fn finish_fixed<const COUNT: usize>(&mut self, mark: Mark, kind: N) -> NodeId {
        if !CST {
            return self.finish(mark, kind);
        }
        let parts = mark.parts as usize;
        let span = TextSpan::bounds(mark.position, self.position);
        let children: &[TaggedChild; COUNT] = self.work.parts[parts..].try_into().unwrap();
        let id = self.tree.append_node(kind, span, children);
        self.work.parts[parts] = id.into();
        self.work.parts.truncate(parts + 1);
        id
    }

    fn atom(&mut self, kind: N) -> NodeId {
        if !CST {
            let mark = self.mark();
            self.eat();
            return self.finish(mark, kind);
        }
        let start = self.position;
        let token = self.accept();
        let span = TextSpan::bounds(start, self.position);
        let id = self.tree.append_node(kind, span, &[token.into()]);
        self.work.parts.push(id.into());
        id
    }

    #[cold]
    #[inline(never)]
    fn diagnose(&mut self, owner: Owner, code: D, span: TextSpan) {
        let d = Diagnostic {
            code,
            span,
            severity: code.severity(),
        };
        if !CST {
            let descendants = match owner {
                Owner::Node(n) => n.index(),
                Owner::Token(t) => t.index(),
                Owner::Trivia(_) => unreachable!(),
            };
            self.work
                .events
                .insert(self.work.events.len() - descendants, (owner, d, 0));
            return;
        }
        match owner {
            Owner::Node(n) => self.tree.nodes[n.index()].contains_diagnostics = true,
            Owner::Token(t) => {
                let token = &mut self.tree.tokens[t.index()];
                token.owns_diagnostics = true;
                token.contains_diagnostics = true;
            }
            Owner::Trivia(_) => {}
        }
        self.work.events.push((owner, d, self.work.events.len()));
    }

    fn push_token(&mut self, token: Token, skipped: Option<NodeId>) -> TokenId {
        let id = TokenId::new(self.tree.tokens.len() as u32).expect("token ID overflow");
        self.tree.tokens.push(token);
        self.tree.token_parents.push(skipped);
        id
    }

    #[cold]
    #[inline(never)]
    fn attach_skipped(&mut self, token: &mut Token, start: u32) -> NodeId {
        // Skipping does not advance the accepted position.
        let last = self.work.skipped.last().unwrap().token().unwrap();
        let end = self.tree.token_full_span(last).end();
        let span = TextSpan::bounds(self.position, end);
        let structure = self
            .tree
            .append_node(N::SkippedTokens, span, &self.work.skipped);
        self.work.skipped.clear();
        let owns = !self.work.runs.is_empty();
        let contains = owns || self.tree.nodes[structure.index()].contains_diagnostics;
        self.tree.skipped.push((start, structure));
        self.tree.trivia.push(Trivia {
            span,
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
        structure
    }

    #[cold]
    #[inline(never)]
    fn begin_recovery(&mut self) {
        if self.recovery_start.is_some() {
            return;
        }
        self.recovery_start = Some(self.index);
        let trivia = self.tree.tokens[self.index].leading_start as usize;
        let input = &mut self.work.input;
        input
            .tokens
            .extend_from_slice(&self.tree.tokens[self.index..]);
        input.trivia.extend_from_slice(&self.tree.trivia[trivia..]);
        self.tree.tokens.truncate(self.index);
        self.tree.token_parents.truncate(self.index);
        self.tree.trivia.truncate(trivia);
    }

    #[cold]
    #[inline(never)]
    fn copy_token(&mut self, accepted: bool) -> TokenId {
        let index = self.index - self.recovery_start.unwrap();
        let mut token = self.work.input.tokens[index];
        let first = token.leading_start;
        let start = self.tree.trivia.len() as u32;
        let skipped = (accepted && !self.work.skipped.is_empty())
            .then(|| self.attach_skipped(&mut token, start));
        let base = self.tree.trivia.len() as u32;
        token.leading_start = start;
        // A refused power RHS or lambda can skip the physical EOF itself.
        // Its trivia must only be copied once, on the accepted EOF.
        if !accepted && self.index == self.eof {
            token.span.start = self.position;
            token.trailing_start = base;
            token.contains_diagnostics = false;
            return self.push_token(token, None);
        }
        let input = &self.work.input;
        let offset = input.tokens[0].leading_start;
        let trivia_end = offset + input.trivia.len() as u32;
        let end = input
            .tokens
            .get(index + 1)
            .map_or(trivia_end, |next| next.leading_start);
        self.tree
            .trivia
            .extend_from_slice(&input.trivia[(first - offset) as usize..(end - offset) as usize]);
        token.trailing_start = base + (token.trailing_start - first);
        let out = self.push_token(token, skipped);
        self.record_lex_diagnostics(out, first, end, base);
        self.index = (self.index + 1).min(self.eof);
        out
    }

    #[cold]
    #[inline(never)]
    fn record_lex_diagnostics(&mut self, out: TokenId, first: u32, end: u32, base: u32) {
        while let Some(&owner) = self.tree.diagnostic_owners.get(self.lex_diag) {
            let mapped = match owner {
                Owner::Trivia(i) if i < end => Owner::Trivia(base + (i - first)),
                Owner::Token(t) if t.index() == self.index => Owner::Token(out),
                _ => break,
            };
            let d = self.tree.diagnostics[self.lex_diag];
            self.work.events.push((mapped, d, self.work.events.len()));
            self.lex_diag += 1;
        }
    }

    // Missing tokens before the next accepted token precede all pending
    // diagnostics from the skipped run in preorder.
    #[cold]
    #[inline(never)]
    fn skip_diagnostics(&mut self, error: Option<D>, span: TextSpan) {
        let token = self.tree.tokens[self.index];
        if token.owns_diagnostics {
            self.work.pending.push(self.tree.diagnostics[self.lex_diag]);
            self.lex_diag += 1;
        }
        if let Some(code) = error {
            self.work.pending.push(Diagnostic {
                code,
                span,
                severity: code.severity(),
            });
        }
        if self.index != self.eof {
            self.index += 1;
            self.trailing_diagnostic(true);
        }
    }

    fn accept_diagnostics(&mut self) -> TokenId {
        let token = self.tree.tokens[self.index];
        self.index = (self.index + 1).min(self.eof);
        if !token.contains_diagnostics && self.work.runs.is_empty() && self.work.pending.is_empty()
        {
            return TokenId::new(0).unwrap();
        }
        let owner = Owner::Token(TokenId::new(0).unwrap());
        if token.owns_diagnostics {
            let d = self.tree.diagnostics[self.lex_diag];
            self.work.events.push((owner, d, 0));
            self.lex_diag += 1;
        }
        let mark = self.work.events.len();
        for d in self.work.runs.drain(..).chain(self.work.pending.drain(..)) {
            self.work.events.push((owner, d, 0));
        }
        if token.contains_diagnostics {
            self.trailing_diagnostic(false);
        }
        TokenId::new((self.work.events.len() - mark) as u32).unwrap()
    }

    // Only an unterminated comment diagnoses trivia; it reaches physical EOF.
    #[cold]
    #[inline(never)]
    fn trailing_diagnostic(&mut self, skipped: bool) {
        if self.index == self.eof
            && let Some(&owner @ Owner::Trivia(_)) = self.tree.diagnostic_owners.get(self.lex_diag)
        {
            let d = self.tree.diagnostics[self.lex_diag];
            self.lex_diag += 1;
            if skipped {
                self.work.pending.push(d);
            } else {
                self.work.events.push((owner, d, 0));
            }
        }
    }

    #[inline]
    fn accept(&mut self) -> TokenId {
        self.suppress = false;
        if !CST {
            self.last_end = Some(self.span().end());
            return self.accept_diagnostics();
        }
        let token = if self.recovery_start.is_none() {
            let id = TokenId::new(self.index as u32).unwrap();
            let item = &self.tree.tokens[self.index];
            if item.contains_diagnostics {
                let first = item.leading_start;
                let end = self.tree.trivia_end(self.index) as u32;
                self.record_lex_diagnostics(id, first, end, first);
            }
            self.index = (self.index + 1).min(self.eof);
            id
        } else {
            self.copy_token(true)
        };
        let item = &self.tree.tokens[token.index()];
        let end = self.tree.trivia_end(token.index());
        self.last_end = Some(item.span.end());
        self.position = if item.trailing_start as usize == end {
            item.span.end()
        } else {
            self.tree.trivia[end - 1].span.end()
        };
        token
    }
    fn eat(&mut self) -> TokenId {
        let token = self.accept();
        if CST {
            self.work.parts.push(token.into());
        }
        token
    }
    #[inline(always)]
    fn eat_if(&mut self, kind: K) -> bool {
        if self.kind() != kind {
            return false;
        }
        self.eat();
        true
    }
    #[cold]
    #[inline(never)]
    fn missing_token(&mut self, kind: K, diagnostic: Option<(D, TextSpan)>) {
        if !CST {
            if let Some((code, span)) = diagnostic {
                self.diagnose(Owner::Token(TokenId::new(0).unwrap()), code, span);
            }
            return;
        }
        self.begin_recovery();
        let start = self.tree.trivia.len() as u32;
        let t = self.push_token(
            Token {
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
            },
            None,
        );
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
    #[cold]
    #[inline(never)]
    fn missing_expr(&mut self) {
        let node = self.finish(self.mark(), N::MissingExpression);
        if !mem::take(&mut self.suppress) {
            self.diagnose(Owner::Node(node), D::ExpressionExpected, self.insertion());
        }
    }

    // Order equal starts by preorder of the owning element, not creation
    // order (children are built before parents). The final key preserves
    // insertion order on the same owner without allocating a stable sort.
    #[cold]
    #[inline(never)]
    fn collect_diagnostics(&mut self, root: NodeId) {
        let w = &mut self.work;
        let tree = &mut self.tree;
        tree.diagnostics.clear();
        tree.diagnostic_owners.clear();
        if !CST {
            debug_assert!(w.pending.is_empty());
            if w.events.len() > 1 {
                for (rank, event) in w.events.iter_mut().enumerate() {
                    event.2 = rank;
                }
                w.events
                    .sort_unstable_by_key(|&(_, d, rank)| (d.span.start, rank));
            }
            tree.diagnostics
                .extend(w.events.drain(..).map(|(_, d, _)| d));
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_parse_never_allocates_recovery_input() {
        let tree = parse(" /* start */ f(1, \n 2) // end", ParseOptions::default());
        assert!(tree.diagnostics.is_empty());
        let input = &tree.workspace.as_ref().unwrap().input;
        assert_eq!(input.tokens.capacity(), 0);
        assert_eq!(input.trivia.capacity(), 0);
    }

    #[test]
    fn recovery_preserves_lexer_owners_across_the_split_and_reuse() {
        let token = |i| Owner::Token(TokenId::new(i).unwrap());
        let mut tree = ParseArena::default();
        for (source, expected) in [
            (
                "  # 2 /* open",
                [
                    (D::UnrecognizedCharacter, token(0)),
                    (D::UnterminatedDelimitedComment, Owner::Trivia(4)),
                ],
            ),
            (
                "VAR a /* tail */\n  # 2 RETURN a",
                [
                    (D::VariableEqualsExpected, token(2)),
                    (D::UnrecognizedCharacter, token(3)),
                ],
            ),
            (
                "(1 /* open",
                [
                    (D::CloseParenExpected, token(2)),
                    (D::UnterminatedDelimitedComment, Owner::Trivia(1)),
                ],
            ),
        ] {
            let root = parse_into(source, ParseOptions::default(), &mut tree);
            assert_eq!(tree.to_full_string(root, source), source);
            assert_eq!(tree.token_parents.len(), tree.tokens.len());
            assert!(tree.token_parents.iter().all(Option::is_some));
            assert_eq!(
                tree.diagnostic_owners,
                expected.map(|(_, owner)| owner),
                "{source}"
            );
            assert_eq!(
                tree.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
                expected.map(|(code, _)| code),
                "{source}"
            );
        }
        let source = " 1 + 2 ";
        let root = parse_into(source, ParseOptions::default(), &mut tree);
        assert_eq!(tree.to_full_string(root, source), source);
        assert!(tree.diagnostics.is_empty() && tree.skipped.is_empty());
    }
}
