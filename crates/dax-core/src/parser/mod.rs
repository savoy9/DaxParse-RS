//! Bottom-up CST builder. A production replaces its suffix of `parts` with one
//! node. Only accepted tokens advance `position`; skipped runs are committed
//! as the next accepted token's first leading trivia.
use crate::{
    DiagCode as D, Diagnostic, DiagnosticOwner as Owner, LexOptions, Node, NodeId, NodeKind as N,
    ParseArena, SourceKind, TaggedChild, TextEdit, TextSpan, Token, TokenId, TokenKind as K,
    TokenState, Trivia, TriviaKind as T,
    arena::slice,
    lex_into,
    rewrite::{SortKey, sort_keys},
};
use alloc::vec::Vec;
use core::mem;
use expressions::Frame;

#[cfg(test)]
mod edit_tests;
mod expressions;
mod frontier;
use frontier::Observer;
#[cfg(feature = "_bindings")]
pub use frontier::{Expected, frontier};
mod recovery;
mod reduced;
#[cfg(not(target_family = "wasm"))]
mod reuse;
mod roots;
mod udf;
pub use reduced::ReducedReferences;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    #[cfg(test)]
    PARSES.with(|n| n.set(n.get() + 1));
    lex_into(source, LexOptions::default(), tree);
    run::<true, false>(source, options, tree, None, ())
}

#[cfg(test)]
extern crate std;
#[cfg(test)]
std::thread_local! {pub(crate) static PARSES: core::cell::Cell<usize> = const {core::cell::Cell::new(0)};}

/// Apply original-source edits and replace `tree` with the parse of `out`.
/// As with [`crate::TextEdit::node`], `tree` must be the unmodified parse of
/// `source`. Errors leave both `out` and `tree` unchanged. All old IDs expire
/// on success, even when tokens or syntax subtrees are reused.
pub fn apply_edits_and_parse_into(
    source: &str,
    edits: &[TextEdit<'_>],
    options: ParseOptions,
    tree: &mut ParseArena,
    out: &mut alloc::string::String,
) -> Result<NodeId, crate::EditError> {
    crate::rewrite::apply_edits_bounded(source, edits, out, u32::MAX as usize)?;
    if !can_reuse(source, edits, out, tree) {
        return Ok(parse_into(out, options, tree));
    }
    let same_options = tree.workspace.as_ref().unwrap().options == options;
    if let [edit] = edits
        && same_options
        && crate::lexer::rename_bracketed(out, *edit, tree)
    {
        return Ok(tree.root().unwrap());
    }
    #[cfg(not(target_family = "wasm"))]
    let site = same_options
        .then(|| reuse::Site::find(tree, edits))
        .flatten();
    // A contextual dotted segment has different boundaries from the raw
    // lexer stream. An edit anywhere can change whether we reach that name.
    if !tree.workspace.as_ref().unwrap().split_decimal && relex(edits, out, tree) {
        #[cfg(not(target_family = "wasm"))]
        if let Some(site) = site
            && site.apply(tree, out, options)
        {
            return Ok(tree.root().unwrap());
        }
        tree.nodes.clear();
        tree.children.clear();
        tree.token_parents.clear();
        Ok(run::<true, false>(out, options, tree, None, ()))
    } else {
        Ok(parse_into(out, options, tree))
    }
}

fn can_reuse(source: &str, edits: &[TextEdit<'_>], out: &str, tree: &ParseArena) -> bool {
    // Bound even intermediate revisions by bytes: neither lexical limit can
    // fire (each element consumes at least a byte, UTF-16 never costs more).
    let limit = crate::MAX_LEXICAL_ELEMENTS.min(crate::MAX_CANDIDATE_LENGTH) as usize / 2;
    !source.is_empty()
        && !out.is_empty()
        && source.len().max(out.len()) <= limit
        && (1..=4).contains(&edits.len())
        && tree.tokens.len() > 1
        && tree.diagnostics.is_empty()
        && tree.skipped.is_empty()
        && tree
            .nodes
            .last()
            .is_some_and(|n| !n.contains_recovery && n.full_span.length as usize == source.len())
        && edits
            .windows(2)
            .all(|pair| pair[0].span.end() <= pair[1].span.start)
        && edits.iter().map(|e| e.span.length as usize).sum::<usize>() <= source.len() / 2
        && edits.iter().map(|e| e.replacement.len()).sum::<usize>() <= out.len() / 2
}

fn relex(edits: &[TextEdit<'_>], out: &str, tree: &mut ParseArena) -> bool {
    // Nearby edits (notably wrapping a single name) may share the same
    // synchronization token. Scan them together rather than falling back.
    let combined;
    let edits = if let [first, .., last] = edits
        && last.span.end() - first.span.start <= 64
    {
        let span = TextSpan::bounds(first.span.start, last.span.end());
        let suffix = tree.tokens.last().unwrap().span.start - span.end();
        combined = [TextEdit {
            span,
            replacement: slice(out, span.start as usize..out.len() - suffix as usize),
        }];
        &combined[..]
    } else {
        edits
    };

    // Recovery only needs its input buffers once parsing starts.
    let input = &mut tree.workspace.as_mut().unwrap().input;
    let mut window = ParseArena {
        tokens: mem::take(&mut input.tokens),
        trivia: mem::take(&mut input.trivia),
        ..Default::default()
    };
    let mut offset = 0;
    let reused = edits.iter().enumerate().all(|(i, edit)| {
        window.clear();
        let mut span = edit.span;
        span.start = span.start.checked_add_signed(offset).unwrap();
        let delta = edit.replacement.len() as i32 - span.length as i32;
        offset += delta;
        let next = edits.get(i + 1).map_or(u32::MAX, |e| {
            e.span.start.checked_add_signed(offset).unwrap()
        });
        let start = span.start.saturating_sub(1) as usize;
        let end = (span.start as usize + edit.replacement.len() + 1).min(out.len());
        !out.as_bytes()[start..end]
            .windows(2)
            .any(|b| b == b"*/" || b == b"/*")
            && crate::lexer::relex_window(out, span, delta, next, tree, &mut window)
    });
    window.clear();
    let input = &mut tree.workspace.as_mut().unwrap().input;
    input.tokens = window.tokens;
    input.trivia = window.trivia;
    reused
}

/// Replace the arena with just the ordered diagnostics, retaining scratch buffers.
/// Unlike [`parse_into`], this builds no tree and records no diagnostic owners.
pub fn validate_into(source: &str, options: ParseOptions, arena: &mut ParseArena) {
    crate::lexer::lex_for_parse(source, LexOptions::default(), arena, false);
    run::<false, false>(source, options, arena, None, ());
}

fn run<const CST: bool, const REFS: bool>(
    source: &str,
    options: ParseOptions,
    tree: &mut ParseArena,
    refs: Option<&mut ReducedReferences>,
    observer: impl Observer,
) -> NodeId {
    if CST {
        tree.reserve_parse();
        tree.token_parents.resize(tree.tokens.len(), None);
    }
    let mut work = tree.workspace.take().unwrap_or_default();
    work.options = options;
    work.split_decimal = false;
    let eof = tree.tokens.len() - 1;
    let terminal = eof > 0 && tree.tokens[eof - 1].state == TokenState::TerminalRecovery;
    let mut p = Parser::<CST, REFS, _> {
        observer,
        source,
        options,
        clean: tree.diagnostics.is_empty(),
        tree,
        work: &mut work,
        eof,
        logical_eof: eof - usize::from(terminal),
        refs,
        index: 0,
        current: K::EndOfFileToken,
        recovery_start: None,
        lex_diag: 0,
        position: 0,
        last_end: None,
        depth: 0,
        parens: 0,
        braces: 0,
        lists: 0,
        defining: false,
        shape_boundary: None,
        visual: Visual::None,
        resync: Resync::Root,
        suppress: false,
    };
    p.current = p.peek(0);
    let root = p.root();
    assert!(
        (p.depth, p.parens, p.braces, p.lists) == (0, 0, 0, 0),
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
    options: ParseOptions,
    split_decimal: bool,
    #[cfg(not(target_family = "wasm"))]
    fragment: Option<alloc::boxed::Box<ParseArena>>,
    input: RecoveryInput,
    parts: Vec<TaggedChild>,
    frames: Vec<Frame>,
    skipped: Vec<TaggedChild>,
    runs: Vec<Diagnostic>,
    pending: Vec<Diagnostic>,
    events: Vec<(Owner, Diagnostic)>,
    order: Vec<SortKey>,
    walk: Vec<Owner>,
    ranks: Vec<u32>,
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

struct Parser<'a, const CST: bool, const REFS: bool, O> {
    observer: O,
    source: &'a str,
    options: ParseOptions,
    tree: &'a mut ParseArena,
    work: &'a mut Workspace,
    eof: usize,
    logical_eof: usize,
    refs: Option<&'a mut ReducedReferences>,
    index: usize,
    current: K,
    // Once false, any unfinished production may contain a diagnostic or recovery.
    clean: bool,
    recovery_start: Option<usize>,
    lex_diag: usize,
    position: u32,
    last_end: Option<u32>,
    depth: i32,
    parens: u32,
    braces: u32,
    lists: u32,
    defining: bool,
    shape_boundary: Option<usize>,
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
    fn append_node(
        &mut self,
        kind: N,
        full_span: TextSpan,
        children: &[TaggedChild],
        clean: bool,
    ) -> NodeId {
        let id = NodeId::new(self.nodes.len() as u32).expect("node ID overflow");
        let mut node = Node {
            kind,
            parent: None,
            first_child: self.children.len() as u32,
            full_span,
            contains_recovery: false,
            contains_diagnostics: false,
        };
        if clean {
            debug_assert!(!kind.is_recovery());
            for &child in children {
                if let Some(n) = child.node() {
                    self.nodes[n.index()].parent = Some(id);
                } else {
                    self.token_parents[child.token().unwrap().index()] = Some(id);
                }
            }
        } else {
            self.link_with_flags(id, &mut node, children);
        }
        self.children.extend_from_slice(children);
        self.nodes.push(node);
        id
    }

    #[cold]
    fn link_with_flags(&mut self, id: NodeId, node: &mut Node, children: &[TaggedChild]) {
        node.contains_recovery = node.kind.is_recovery();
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
    }
}

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    // Positions saved by productions and lexer diagnostic owners stay absolute,
    // even when the remaining input moves out of the tree.
    fn input_token(&self, index: usize) -> &Token {
        if CST && let Some(start) = self.recovery_start {
            &self.work.input.tokens[index - start]
        } else {
            &self.tree.tokens[index]
        }
    }

    fn remaining(&self) -> &[Token] {
        if let Some(start) = self.recovery_start {
            &self.work.input.tokens[self.index - start..]
        } else {
            &self.tree.tokens[self.index..]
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
        debug_assert_eq!(self.current, self.peek(0));
        self.current
    }
    #[inline]
    fn advance(&mut self) {
        self.index = (self.index + 1).min(self.eof);
        self.current = self.peek(0);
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
            if REFS {
                self.refs.as_mut().unwrap().reduce(self.source, kind);
            }
            // Validation handles count descendant events. An owner diagnosed
            // at reduction time sorts before that suffix in preorder.
            return NodeId::new(self.work.events.len() as u32 - mark.parts).unwrap();
        }
        let parts = mark.parts as usize;
        let span = TextSpan::bounds(mark.position, self.position);
        self.clean &= !kind.is_recovery();
        let id = self
            .tree
            .append_node(kind, span, &self.work.parts[parts..], self.clean);
        self.work.parts.truncate(parts);
        self.work.parts.push(id.into());
        id
    }

    fn finish_fixed<const COUNT: usize>(&mut self, mark: Mark, kind: N) -> NodeId {
        // The shared reduction keeps fixed-arity append loops out of the WASM bundle.
        if !CST || cfg!(target_arch = "wasm32") {
            return self.finish(mark, kind);
        }
        let parts = mark.parts as usize;
        let span = TextSpan::bounds(mark.position, self.position);
        let children: &[TaggedChild; COUNT] = self.work.parts[parts..].try_into().unwrap();
        let id = self.tree.append_node(kind, span, children, self.clean);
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
        let id = self
            .tree
            .append_node(kind, span, &[token.into()], self.clean);
        self.work.parts.push(id.into());
        id
    }

    #[cold]
    #[inline(never)]
    fn diagnose(&mut self, owner: Owner, code: D, span: TextSpan) {
        if O::ACTIVE && code.severity() == crate::Severity::Error {
            self.observer
                .error(self.index == self.eof, span.length == 0);
        }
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
                .insert(self.work.events.len() - descendants, (owner, d));
            return;
        }
        self.clean = false;
        match owner {
            Owner::Node(n) => self.tree.nodes[n.index()].contains_diagnostics = true,
            Owner::Token(t) => {
                let token = &mut self.tree.tokens[t.index()];
                token.owns_diagnostics = true;
                token.contains_diagnostics = true;
            }
            Owner::Trivia(_) => {}
        }
        self.work.events.push((owner, d));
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
            .append_node(N::SkippedTokens, span, &self.work.skipped, false);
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
            self.work.events.push((Owner::Trivia(start), d));
        }
        structure
    }

    #[cold]
    #[inline(never)]
    fn begin_recovery(&mut self) {
        if self.recovery_start.is_some() {
            return;
        }
        self.clean = false;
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
        self.advance();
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
            self.work.events.push((mapped, d));
            self.lex_diag += 1;
        }
    }

    // Missing tokens before the next accepted token precede all pending
    // diagnostics from the skipped run in preorder.
    #[cold]
    #[inline(never)]
    fn skip_diagnostics(&mut self, error: Option<D>, span: TextSpan) {
        let token = self.tree.tokens[self.index];
        if REFS {
            self.refs.as_mut().unwrap().skipping = true;
        }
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
            self.advance();
            self.trailing_diagnostic(true);
        }
    }

    fn accept_diagnostics(&mut self) -> TokenId {
        if REFS {
            let refs = self.refs.as_mut().unwrap();
            if mem::take(&mut refs.skipping) {
                refs.reduce(self.source, N::SkippedTokens);
            }
        }
        let token = self.tree.tokens[self.index];
        self.advance();
        if !token.contains_diagnostics && self.work.runs.is_empty() && self.work.pending.is_empty()
        {
            return TokenId::new(0).unwrap();
        }
        let owner = Owner::Token(TokenId::new(0).unwrap());
        if token.owns_diagnostics {
            let d = self.tree.diagnostics[self.lex_diag];
            self.work.events.push((owner, d));
            self.lex_diag += 1;
        }
        let mark = self.work.events.len();
        for d in self.work.runs.drain(..).chain(self.work.pending.drain(..)) {
            self.work.events.push((owner, d));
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
                self.work.events.push((owner, d));
            }
        }
    }

    #[inline(always)]
    fn accept(&mut self) -> TokenId {
        self.suppress = false;
        if !CST {
            self.last_end = Some(self.span().end());
            return self.accept_diagnostics();
        }
        if self.clean {
            let id = TokenId::new(self.index as u32).unwrap();
            // The next token bounds this one's trivia. A clean stream has a
            // physical EOF and no terminal recovery token to mask.
            let end = if let Some(next) = self.tree.tokens.get(self.index + 1) {
                self.index += 1;
                self.current = next.kind;
                next.leading_start as usize
            } else {
                self.tree.trivia.len()
            };
            self.accept_span(id, end);
            return id;
        }
        self.accept_with_flags()
    }

    #[inline(always)]
    fn accept_span(&mut self, token: TokenId, end: usize) {
        let item = &self.tree.tokens[token.index()];
        self.last_end = Some(item.span.end());
        self.position = if item.trailing_start as usize == end {
            item.span.end()
        } else {
            self.tree.trivia[end - 1].span.end()
        };
    }

    #[cold]
    fn accept_with_flags(&mut self) -> TokenId {
        let id = if self.recovery_start.is_some() {
            self.copy_token(true)
        } else {
            let id = TokenId::new(self.index as u32).unwrap();
            let item = &self.tree.tokens[self.index];
            if item.contains_diagnostics {
                let first = item.leading_start;
                let end = self.tree.trivia_end(self.index) as u32;
                self.record_lex_diagnostics(id, first, end, first);
            }
            self.advance();
            id
        };
        self.accept_span(id, self.tree.trivia_end(id.index()));
        id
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
        self.offer(&[kind]);
        if self.kind() != kind {
            return false;
        }
        self.eat();
        true
    }
    #[cold]
    #[inline(never)]
    fn missing_token(&mut self, kind: K, diagnostic: Option<(D, TextSpan)>) {
        if O::ACTIVE && self.index == self.eof {
            self.observer.stop(true);
        }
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
        }
        let nodes = tree.nodes.len();
        let tokens = tree.tokens.len();
        let slot = |o: Owner| match o {
            Owner::Node(n) => n.index(),
            Owner::Token(t) => nodes + t.index(),
            Owner::Trivia(i) => nodes + tokens + i as usize,
        };
        let ranked = CST && w.events.len() > 1;
        if ranked {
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
        }
        w.order
            .extend(w.events.iter().enumerate().map(|(i, &(owner, d))| {
                let rank = if ranked { w.ranks[slot(owner)] } else { 0 };
                (d.span.start, rank, i as u32)
            }));
        sort_keys(&mut w.order);
        for (_, _, i) in w.order.drain(..) {
            let (owner, d) = w.events[i as usize];
            tree.diagnostics.push(d);
            if CST {
                tree.diagnostic_owners.push(owner);
            }
        }
        w.events.clear();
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
    fn clean_stream_switches_to_flag_propagation_without_a_token_split() {
        let mut tree = ParseArena::default();
        for (source, source_kind, diagnostics, recovery) in [
            ("= 1 + 2", SourceKind::Expression, true, false),
            ("1 +", SourceKind::Expression, true, true),
            ("foo EVALUATE 1", SourceKind::Query, true, true),
            ("EVALUATE 1", SourceKind::Query, false, false),
        ] {
            let options = ParseOptions {
                source_kind,
                ..Default::default()
            };
            let root = parse_into(source, options, &mut tree);
            let node = &tree.nodes[root.index()];
            assert_eq!(node.contains_diagnostics, diagnostics, "{source}");
            assert_eq!(node.contains_recovery, recovery, "{source}");
            assert_eq!(tree.to_full_string(root, source), source);
            assert_eq!(tree.workspace.as_ref().unwrap().input.tokens.capacity(), 0);
        }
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
