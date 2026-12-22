use crate::{
    DiagCode as D, Diagnostic, DiagnosticOwner, ParseArena, TextSpan, Token, TokenId,
    TokenKind as K, TokenState, Trivia, TriviaKind as T, arena::slice,
};

#[derive(Clone, Copy, Debug)]
pub struct LexOptions {
    pub max_elements: i32,
    /// Counts UTF-16 code units, including delimiters.
    pub max_candidate_len: i32,
}

impl Default for LexOptions {
    fn default() -> Self {
        Self {
            max_elements: crate::MAX_LEXICAL_ELEMENTS as i32,
            max_candidate_len: crate::MAX_CANDIDATE_LENGTH as i32,
        }
    }
}

pub fn lex(source: &str, options: LexOptions) -> ParseArena {
    let mut arena = ParseArena::default();
    lex_into(source, options, &mut arena);
    arena
}

/// Replace the arena's contents, retaining capacity. Spans address `source`.
///
/// # Panics
/// If byte offsets exceed u32 or the number of tokens exceeds the 31-bit ID space.
pub fn lex_into(source: &str, options: LexOptions, arena: &mut ParseArena) {
    lex_for_parse(source, options, arena, true);
}

pub(crate) fn lex_for_parse(
    source: &str,
    options: LexOptions,
    arena: &mut ParseArena,
    store_trivia: bool,
) {
    let end = u32::try_from(source.len()).expect("source exceeds the arena byte range");
    arena.clear();
    arena.reserve_lex(
        source.len(),
        options.max_elements.max(0) as usize,
        store_trivia,
    );
    // Every element consumes a byte and each UTF-16 unit costs at least a byte.
    let limit = options.max_candidate_len.min(options.max_elements).max(0);
    // Share one checked scanner for whole and incremental parses on wasm32.
    if !cfg!(target_arch = "wasm32") && source.len() <= limit as usize {
        if store_trivia {
            scan_elements::<false, true>(source, options, arena, true, None);
        } else {
            scan_elements::<false, false>(source, options, arena, false, None);
        }
    } else {
        scan_elements::<true, false>(source, options, arena, store_trivia, None);
    }
    // Only an unterminated block comment can diagnose trivia, and it always
    // reaches physical EOF. Final trivia never splits, even after a newline.
    let owner = arena.tokens.len().saturating_sub(1);
    push_token(
        arena,
        K::EndOfFileToken,
        TextSpan {
            start: end,
            length: 0,
        },
        TokenState::Terminated,
        arena.tokens.is_empty().then_some(0),
        false,
    );
    if matches!(
        arena.diagnostic_owners.last(),
        Some(DiagnosticOwner::Trivia(_))
    ) {
        arena.tokens[owner].contains_diagnostics = true;
    }
}

/// Both spellings start with `[`, so no earlier candidate can change. Scan
/// against the suffix too: a following `]` could escape the intended closer.
pub(crate) fn rename_bracketed(
    source: &str,
    edit: crate::TextEdit<'_>,
    tree: &mut ParseArena,
) -> bool {
    if !edit.replacement.starts_with('[') {
        return false;
    }
    let i = tree
        .tokens
        .partition_point(|t| t.span.start < edit.span.start);
    let token = &mut tree.tokens[i];
    if token.kind != K::BracketedIdentifierToken || token.span != edit.span {
        return false;
    }
    let start = edit.span.start as usize;
    let mut candidate = Candidate {
        text: source,
        pos: start + 1,
        remaining: crate::MAX_CANDIDATE_LENGTH as i32 - 1,
        line_break: false,
        error: None,
    };
    candidate.bracketed();
    if candidate.pos != start + edit.replacement.len() || candidate.error.is_some() {
        return false;
    }

    // The parser never interprets bracketed name text. Kind, adjacency,
    // trivia and options are identical, so only byte ranges can change.
    let delta = edit.replacement.len() as i32 - edit.span.length as i32;
    if delta != 0 {
        token.span.length = edit.replacement.len() as u32;
        let trivia = token.trailing_start as usize;
        shift_suffix(tree, i + 1, trivia, delta, 0);
        shift_nodes(&mut tree.nodes, edit.span.end(), delta);
    }
    true
}

/// Rescan between two token ends. At either boundary the lexer has no pending
/// trivia split, and all trivia following the boundary belongs to the next run.
pub(crate) fn relex_window(
    source: &str,
    change: TextSpan,
    delta: i32,
    next_edit: u32,
    tree: &mut ParseArena,
    window: &mut ParseArena,
) -> bool {
    // Number exponents can look three bytes past a token (e.g. `1e+?`).
    // Retain only tokens whose entire lookahead is unchanged.
    let eof = tree.tokens.len() - 1;
    let first = tree.tokens[..eof].partition_point(|t| t.span.end() + 3 <= change.start);
    let (start, trivia_start) = if first == 0 {
        (0, 0)
    } else {
        let prev = tree.tokens[first - 1];
        (prev.span.end(), prev.trailing_start)
    };
    let last = tree.tokens[..eof].partition_point(|t| t.span.end() <= change.end());
    let anchor = tree.tokens[last];
    let stop = anchor.span.end().checked_add_signed(delta).unwrap();
    let trivia_end = anchor.trailing_start;
    if (last == eof && next_edit != u32::MAX)
        || stop + 3 > next_edit
        || tree.trivia[trivia_start as usize..trivia_end as usize]
            .iter()
            .any(|t| t.kind == T::DelimitedCommentTrivia)
    {
        return false;
    }

    // Scan against the *whole* new source: an escaped delimiter, merged
    // number, etc. can run past stop. Only a token ending exactly there
    // proves synchronization; EOF instead owns the final unsplit trivia run.
    if !scan_elements::<{ cfg!(target_arch = "wasm32") }, false>(
        source,
        LexOptions::default(),
        window,
        true,
        Some(start as usize..stop as usize),
    ) || window
        .trivia
        .iter()
        .any(|t| t.kind == T::DelimitedCommentTrivia)
        || (last != eof && window.tokens.last().is_none_or(|t| t.span.end() != stop))
        || (first == 0 && window.tokens.is_empty())
    {
        return false;
    }

    let end = (last + 1).min(eof);
    let trivia_delta = window.trivia.len() as i32 - (trivia_end - trivia_start) as i32;
    let changed = &mut window.tokens;
    for token in &mut *changed {
        token.leading_start += trivia_start;
        token.trailing_start += trivia_start;
    }
    replace(&mut tree.tokens, first, end, changed);
    replace(
        &mut tree.trivia,
        trivia_start as usize,
        trivia_end as usize,
        &window.trivia,
    );
    shift_suffix(
        tree,
        first + changed.len(),
        trivia_start as usize + window.trivia.len(),
        delta,
        trivia_delta,
    );
    true
}

pub(crate) fn shift_nodes(nodes: &mut [crate::Node], end: u32, delta: i32) {
    for node in nodes {
        let span = &mut node.full_span;
        if span.start >= end {
            span.start = span.start.wrapping_add_signed(delta);
        } else if span.end() >= end {
            span.length = span.length.wrapping_add_signed(delta);
        }
    }
}

pub(crate) fn replace<T: Copy>(
    items: &mut alloc::vec::Vec<T>,
    start: usize,
    end: usize,
    new: &[T],
) {
    let len = items.len();
    let next = start + new.len();
    if next > end {
        items.extend_from_slice(&new[..next - end]);
    }
    items.copy_within(end..len, next);
    items.truncate(next + (len - end));
    items[start..next].copy_from_slice(new);
}

// The suffix follows all replaced bytes/trivia. Both revisions fit well
// within u32 by the caller's size guard, even for shrinking windows.
fn shift_suffix(tree: &mut ParseArena, token: usize, trivia: usize, delta: i32, trivia_delta: i32) {
    for t in &mut tree.tokens[token..] {
        t.span.start = t.span.start.wrapping_add_signed(delta);
        if trivia_delta != 0 {
            t.leading_start = t.leading_start.wrapping_add_signed(trivia_delta);
            t.trailing_start = t.trailing_start.wrapping_add_signed(trivia_delta);
        }
    }
    if delta != 0 {
        for t in &mut tree.trivia[trivia..] {
            t.span.start = t.span.start.wrapping_add_signed(delta);
        }
    }
}

// Specialize only the common native whole-tree scan. Validation and
// incremental windows share the other instantiation.
fn scan_elements<const LIMITED: bool, const FULL: bool>(
    source: &str,
    options: LexOptions,
    arena: &mut ParseArena,
    store_trivia: bool,
    window: Option<core::ops::Range<usize>>,
) -> bool {
    let speculative = !FULL && window.is_some();
    let core::ops::Range {
        start: mut pos,
        end: stop,
    } = if FULL {
        0..source.len()
    } else {
        window.unwrap_or(0..source.len())
    };
    // All initial trivia leads the first token, even across line breaks.
    let mut split = (pos == 0).then_some(0);
    let mut elements_left = options.max_elements.max(0);
    let limit = options.max_candidate_len.max(0);
    let bytes = source.as_bytes();
    while pos < stop {
        let start = pos;
        let mut error = None;
        let mut line_break = false;
        let mut input = &bytes[start..];
        if LIMITED {
            elements_left -= 1;
            // One byte of lookahead distinguishes an exact fit from overflow.
            // Only the ASCII path uses this potentially partial UTF-8 slice.
            input = &input[..input.len().min(limit as usize + 1)];
        }
        let kind = if LIMITED && elements_left < 0 {
            error = Some(D::ElementCountExceeded);
            pos = bytes.len();
            Element::Token(K::BadToken)
        } else if let Some((element, len)) = simple(input) {
            if LIMITED && len > limit as usize {
                error = Some(D::CandidateLengthExceeded);
                pos = bytes.len();
                Element::Token(K::BadToken)
            } else {
                pos += len;
                element
            }
        } else {
            let mut cursor = Candidate {
                text: source,
                pos: start,
                remaining: limit,
                line_break: false,
                error: None,
            };
            let element = cursor.scan(input[0]);
            if cursor.remaining < 0 {
                error = Some(D::CandidateLengthExceeded);
                pos = bytes.len();
                Element::Token(K::BadToken)
            } else {
                pos = cursor.pos;
                line_break = cursor.line_break;
                error = cursor.error;
                element
            }
        };
        // The full parse will report the error; don't allocate speculative diagnostics.
        if speculative && error.is_some() {
            return false;
        }
        let span = TextSpan::bounds(start as u32, pos as u32);
        let owner = match kind {
            Element::Trivia(kind) => {
                let id = arena.trivia.len() as u32;
                if FULL || store_trivia {
                    arena.trivia.push(Trivia {
                        span,
                        kind,
                        terminated: error.is_none(),
                        owns_diagnostics: error.is_some(),
                        contains_diagnostics: error.is_some(),
                    });
                    if kind == T::EndOfLineTrivia || line_break {
                        split.get_or_insert(id + 1);
                    }
                } else if error.is_none() {
                    continue;
                }
                // Validation needs only the owner tag for a trailing comment.
                DiagnosticOwner::Trivia(id)
            }
            Element::Token(kind) => {
                let state = match error {
                    Some(D::CandidateLengthExceeded | D::ElementCountExceeded) => {
                        TokenState::TerminalRecovery
                    }
                    None | Some(D::UnrecognizedCharacter) => TokenState::Terminated,
                    _ => TokenState::Unterminated,
                };
                let id = push_token(arena, kind, span, state, split.take(), error.is_some());
                DiagnosticOwner::Token(id)
            }
        };
        if let Some(code) = error {
            arena.diagnostics.push(Diagnostic {
                span,
                code,
                severity: code.severity(),
            });
            arena.diagnostic_owners.push(owner);
        }
    }
    true
}

fn push_token(
    arena: &mut ParseArena,
    kind: K,
    span: TextSpan,
    state: TokenState,
    split: Option<u32>,
    diagnosed: bool,
) -> TokenId {
    let id = TokenId::new(arena.tokens.len() as u32).expect("too many tokens for arena");
    let trailing_start = arena.trivia.len() as u32;
    let leading_start = split.unwrap_or(trailing_start);
    arena.tokens.push(Token {
        span,
        leading_start,
        trailing_start,
        kind,
        state,
        owns_diagnostics: diagnosed,
        contains_diagnostics: diagnosed,
    });
    id
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Fixed(K),
    Equals,
    Space,
    Eol,
    Letter,
    Digit,
    Bracket,
    Quote,
    DoubleQuote,
    Unicode,
    Other,
}

const CLASS: [Class; 256] = {
    use Class::*;
    let mut table = [Other; 256];
    let mut i = 0;
    while i < table.len() {
        table[i] = match i as u8 {
            b'(' => Fixed(K::OpenParenToken),
            b')' => Fixed(K::CloseParenToken),
            b'{' => Fixed(K::OpenBraceToken),
            b'}' => Fixed(K::CloseBraceToken),
            b',' => Fixed(K::CommaToken),
            b'@' => Fixed(K::AtToken),
            b':' => Fixed(K::ColonToken),
            b'+' => Fixed(K::PlusToken),
            b'*' => Fixed(K::StarToken),
            b'^' => Fixed(K::CaretToken),
            b'=' => Equals,
            b'[' => Bracket,
            b'\'' => Quote,
            b'"' => DoubleQuote,
            b' ' | b'\t' | 0x0b | 0x0c => Space,
            b'\r' | b'\n' => Eol,
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => Letter,
            b'0'..=b'9' => Digit,
            0x80..=0xff => Unicode,
            _ => Other,
        };
        i += 1;
    }
    table
};

fn unicode_horizontal(c: char) -> bool {
    matches!(
        c,
        '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

pub(crate) fn eol(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

const fn repeat(byte: u8) -> u64 {
    u64::from_le_bytes([byte; 8])
}

pub(crate) const HIGH: u64 = repeat(0x80);

// Borrows can mark later lanes; the first matching lane is always exact.
#[inline]
pub(crate) fn matches_byte(word: u64, byte: u8) -> u64 {
    let x = word ^ repeat(byte);
    x.wrapping_sub(repeat(1)) & !x & HIGH
}

fn prefix_len(bytes: &[u8], stop: impl Fn(u64) -> u64, keep: impl Fn(u8) -> bool) -> usize {
    let (words, tail) = bytes.as_chunks::<8>();
    for (i, &bytes) in words.iter().enumerate() {
        let mask = stop(u64::from_le_bytes(bytes)) & HIGH;
        if mask != 0 {
            return i * 8 + mask.trailing_zeros() as usize / 8;
        }
    }
    words.len() * 8 + tail.iter().position(|&b| !keep(b)).unwrap_or(tail.len())
}

pub(crate) fn find_byte(bytes: &[u8], byte: u8) -> usize {
    prefix_len(bytes, |word| matches_byte(word, byte), |b| b != byte)
}

fn identifier_stop(word: u64) -> u64 {
    // Mask off bit 7 so the additions never carry between lanes. The high
    // bit of each sum tests whether that byte is at or above the threshold.
    let ascii = word & !HIGH;
    let folded = ascii | repeat(0x20);
    let letters = (folded + repeat(128 - b'a')) & !(folded + repeat(127 - b'z'));
    let digits = (ascii + repeat(128 - b'0')) & !(ascii + repeat(127 - b'9'));
    let not_underscore = (ascii ^ repeat(b'_')) + repeat(127);
    word | (!(letters | digits) & not_underscore)
}

enum Element {
    Token(K),
    Trivia(T),
}

// Only return complete ASCII elements: their byte and UTF-16 lengths agree.
// Complex tokens and mixed whitespace use the budgeted scanner below.
#[inline(always)]
fn simple(bytes: &[u8]) -> Option<(Element, usize)> {
    let b = bytes[0];
    let rest = &bytes[1..];
    let mut len = 1;
    let kind = match CLASS[b as usize] {
        Class::Fixed(kind) => kind,
        Class::Equals if !matches!(rest.first(), Some(b'=' | b'>')) => K::EqualsToken,
        Class::Eol => {
            len += usize::from(b == b'\r' && rest.first() == Some(&b'\n'));
            return Some((Element::Trivia(T::EndOfLineTrivia), len));
        }
        Class::Space => {
            while let Some(&next) = bytes.get(len) {
                match CLASS[next as usize] {
                    Class::Space if len < 8 => len += 1,
                    Class::Space | Class::Unicode => return None,
                    _ => break,
                }
            }
            return Some((Element::Trivia(T::WhitespaceTrivia), len));
        }
        Class::Letter => {
            if matches!(b, b'd' | b'D') && matches!(rest, [b't' | b'T', b'"', ..]) {
                return None;
            }
            // Keep short names and common calls like SUM on the scalar path.
            let is_part = |b: u8| matches!(CLASS[b as usize], Class::Letter | Class::Digit);
            while let Some(&next) = bytes.get(len)
                && is_part(next)
            {
                len += 1;
                if len == 4 {
                    len += prefix_len(&bytes[len..], identifier_stop, is_part);
                    break;
                }
            }
            keyword_bytes(&bytes[..len])
        }
        Class::Digit => {
            while bytes.get(len).is_some_and(u8::is_ascii_digit) {
                if len == 8 {
                    return None;
                }
                len += 1;
            }
            if matches!(bytes.get(len), Some(b'.' | b'e' | b'E')) {
                return None;
            }
            K::IntegerLiteralToken
        }
        Class::Bracket => {
            len += simple_delimited(rest, b']')?;
            K::BracketedIdentifierToken
        }
        Class::Quote => {
            len += simple_delimited(rest, b'\'')?;
            K::QuotedIdentifierToken
        }
        Class::DoubleQuote => {
            len += simple_delimited(rest, b'"')?;
            K::StringLiteralToken
        }
        _ => return None,
    };
    Some((Element::Token(kind), len))
}

#[inline]
fn simple_delimited(bytes: &[u8], close: u8) -> Option<usize> {
    let n = prefix_len(
        bytes,
        |word| {
            let mut mask = matches_byte(word, close) | word;
            if close != b'"' {
                mask |= matches_byte(word, b'\r') | matches_byte(word, b'\n');
            }
            mask
        },
        |b| b.is_ascii() && b != close && (close == b'"' || !matches!(b, b'\r' | b'\n')),
    );
    // Newlines in names, non-ASCII and escaped closers need the full scanner.
    (bytes.get(n) == Some(&close) && bytes.get(n + 1) != Some(&close)).then_some(n + 1)
}

struct Candidate<'s> {
    text: &'s str,
    pos: usize,
    remaining: i32,
    line_break: bool,
    error: Option<D>,
}

impl<'s> Candidate<'s> {
    fn unicode(&self) -> char {
        slice(self.text, self.pos..).chars().next().unwrap()
    }

    fn advance_unicode(&mut self, c: char) {
        self.pos += c.len_utf8();
        self.remaining -= c.len_utf16() as i32;
    }

    fn advance_ascii(&mut self, count: usize) {
        self.pos += count;
        self.remaining -= count as i32;
    }

    fn rest(&self) -> &'s [u8] {
        // Stop every scanner on overflow, even for an unclosed nested comment.
        // The outer loop replaces the provisional result with terminal recovery.
        if self.remaining < 0 {
            return &[];
        }
        &self.text.as_bytes()[self.pos..]
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.rest().first() != Some(&byte) {
            return false;
        }
        self.advance_ascii(1);
        true
    }

    fn consume_ascii(&mut self, predicate: impl Fn(u8) -> bool) {
        while let Some(&b) = self.rest().first() {
            if !predicate(b) {
                break;
            }
            self.advance_ascii(1);
        }
    }

    fn skip_ascii(&mut self, stop: impl Fn(u64) -> u64, keep: impl Fn(u8) -> bool) {
        let bytes = self.rest();
        // Include the first excess unit so equality stays legal even at i32::MAX.
        let end = bytes.len().min(self.remaining.max(0) as usize + 1);
        let count = prefix_len(&bytes[..end], |word| word | stop(word), keep);
        self.pos += count;
        self.remaining = (i64::from(self.remaining) - count as i64) as i32;
    }

    fn skip_until<const N: usize>(&mut self, stops: &[u8; N]) {
        self.skip_ascii(
            |word| {
                stops
                    .iter()
                    .fold(0, |mask, &b| mask | matches_byte(word, b))
            },
            |b| b.is_ascii() && !stops.contains(&b),
        );
    }

    fn scan(&mut self, b: u8) -> Element {
        let start = self.pos;
        let class = CLASS[b as usize];
        if class == Class::Unicode {
            let c = self.unicode();
            self.advance_unicode(c);
            return match c {
                '\u{feff}' if start == 0 => Element::Trivia(T::ByteOrderMarkTrivia),
                c if unicode_horizontal(c) => self.whitespace(),
                c if eol(c) => Element::Trivia(T::EndOfLineTrivia),
                _ => self.unrecognized(),
            };
        }
        self.advance_ascii(1);
        match class {
            Class::Space => self.whitespace(),
            Class::Digit => self.number(false),
            Class::Letter => {
                // Only the dt" prefix falls through the ASCII identifier path.
                debug_assert!(matches!(b, b'd' | b'D'));
                self.advance_ascii(2);
                self.delimited(b'"', K::DateLiteralToken, D::UnterminatedDateLiteral)
            }
            _ => self.punctuation(b),
        }
    }

    fn whitespace(&mut self) -> Element {
        while let Some(&b) = self.rest().first() {
            match CLASS[b as usize] {
                Class::Space => self.skip_ascii(
                    |word| {
                        // Exact equality per byte: unlike matches_byte, no cross-lane
                        // borrow is allowed when complementing the result.
                        let low = word & !HIGH;
                        let eq = |b| !((low ^ repeat(b)) + repeat(0x7f));
                        !(eq(b' ') | eq(b'\t') | eq(0x0b) | eq(0x0c))
                    },
                    |b| CLASS[b as usize] == Class::Space,
                ),
                Class::Unicode => {
                    let c = self.unicode();
                    if !unicode_horizontal(c) {
                        break;
                    }
                    self.advance_unicode(c);
                }
                _ => break,
            }
        }
        Element::Trivia(T::WhitespaceTrivia)
    }

    fn unrecognized(&mut self) -> Element {
        self.error = Some(D::UnrecognizedCharacter);
        Element::Token(K::BadToken)
    }

    fn punctuation(&mut self, b: u8) -> Element {
        Element::Token(match b {
            b'/' | b'-' if self.take(b) => {
                let kind = if b == b'-' {
                    T::DashDashCommentTrivia
                } else if self.rest().first() == Some(&b'/') {
                    T::DocumentationCommentTrivia
                } else {
                    T::SlashSlashCommentTrivia
                };
                self.consume_content(b"\r\n", false);
                return Element::Trivia(kind);
            }
            b'/' if self.take(b'*') => return self.block_comment(),
            b'"' => return self.delimited(b'"', K::StringLiteralToken, D::UnterminatedString),
            b'\'' => {
                return self.delimited(
                    b'\'',
                    K::QuotedIdentifierToken,
                    D::UnterminatedQuotedIdentifier,
                );
            }
            b'[' => return self.bracketed(),
            b'.' if self.rest().first().is_some_and(u8::is_ascii_digit) => {
                return self.number(true);
            }
            b'.' => K::DotToken,
            b'-' => K::MinusToken,
            b'/' => K::SlashToken,
            b'&' if self.take(b'&') => K::AndAndToken,
            b'&' => K::AmpersandToken,
            b'=' if self.take(b'=') => K::StrictEqualsToken,
            b'=' if self.take(b'>') => K::LambdaArrowToken,
            b'=' => K::EqualsToken,
            b'<' if self.take(b'>') => K::NotEqualsToken,
            b'<' if self.take(b'=') => K::LessThanOrEqualsToken,
            b'<' => K::LessThanToken,
            b'>' if self.take(b'=') => K::GreaterThanOrEqualsToken,
            b'>' => K::GreaterThanToken,
            b'|' if self.take(b'|') => K::OrOrToken,
            _ => return self.unrecognized(),
        })
    }

    fn bracketed(&mut self) -> Element {
        self.delimited(
            b']',
            K::BracketedIdentifierToken,
            D::UnterminatedBracketedIdentifier,
        )
    }

    fn number(&mut self, mut decimal: bool) -> Element {
        self.consume_ascii(|b| b.is_ascii_digit());
        if !decimal && matches!(self.rest(), [b'.', b'0'..=b'9', ..]) {
            decimal = true;
            self.advance_ascii(1);
            self.consume_ascii(|b| b.is_ascii_digit());
        }
        let exponent = match self.rest() {
            [b'e' | b'E', b'0'..=b'9', ..] => 1,
            [b'e' | b'E', b'+' | b'-', b'0'..=b'9', ..] => 2,
            _ => 0,
        };
        if exponent > 0 {
            self.advance_ascii(exponent);
            self.consume_ascii(|b| b.is_ascii_digit());
            Element::Token(K::ScientificLiteralToken)
        } else if decimal {
            Element::Token(K::DecimalLiteralToken)
        } else {
            Element::Token(K::IntegerLiteralToken)
        }
    }

    fn consume_content<const N: usize>(&mut self, stops: &[u8; N], multiline: bool) {
        loop {
            self.skip_until(stops);
            if !matches!(self.rest().first(), Some(0x80..)) {
                return;
            }
            while matches!(self.rest().first(), Some(0x80..)) {
                let c = self.unicode();
                if !multiline && eol(c) {
                    return;
                }
                self.advance_unicode(c);
            }
        }
    }

    fn delimited(&mut self, close: u8, kind: K, error: D) -> Element {
        loop {
            if close == b'"' {
                self.consume_content(b"\"", true);
            } else {
                self.consume_content(&[close, b'\r', b'\n'], false);
            }
            if !self.take(close) {
                self.error = Some(error);
                return Element::Token(kind);
            }
            if !self.take(close) {
                return Element::Token(kind);
            }
        }
    }

    fn block_comment(&mut self) -> Element {
        let mut depth = 1_u32;
        loop {
            self.skip_until(b"/*\r\n");
            let Some(&b) = self.rest().first() else { break };
            if !b.is_ascii() {
                let c = self.unicode();
                self.advance_unicode(c);
                self.line_break |= eol(c);
                continue;
            }
            self.advance_ascii(1);
            if b == b'/' && self.take(b'*') {
                depth += 1;
            } else if b == b'*' && self.take(b'/') {
                depth -= 1;
                if depth == 0 {
                    return Element::Trivia(T::DelimitedCommentTrivia);
                }
            } else {
                self.line_break |= CLASS[b as usize] == Class::Eol;
            }
        }
        self.error = Some(D::UnterminatedDelimitedComment);
        Element::Trivia(T::DelimitedCommentTrivia)
    }
}

pub(crate) fn keyword(text: &str) -> K {
    keyword_bytes(text.as_bytes())
}

fn keyword_bytes(bytes: &[u8]) -> K {
    let word = match bytes.len() {
        2 => u16::from_le_bytes([bytes[0], bytes[1]]) as u64,
        3 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]) as u64,
        4..=8 => {
            // Overlapping loads agree in every shared byte, even for length 4.
            let head = u32::from_le_bytes(*bytes.first_chunk().unwrap()) as u64;
            let tail = u32::from_le_bytes(*bytes.last_chunk().unwrap()) as u64;
            head | (tail << (8 * (bytes.len() - 4)))
        }
        _ => return K::IdentifierToken,
    };
    // Bare identifiers contain only ASCII letters, digits and '_'. Setting
    // bit 5 lowercases letters and turns zero padding into spaces.
    let folded = word | 0x2020_2020_2020_2020;
    let slot = keyword_slot(folded);
    if KEYWORDS.0[slot] == folded {
        KEYWORDS.1[slot]
    } else {
        K::IdentifierToken
    }
}

// Perfect only for the keyword set. Other identifiers must match the whole word.
const fn keyword_slot(word: u64) -> usize {
    (word.wrapping_mul(0x5959_5959_5959_5946) >> 59) as usize
}

const KEYWORDS: ([u64; 32], [K; 32]) = {
    let entries = [
        (b"define  ", K::DefineKeyword),
        (b"evaluate", K::EvaluateKeyword),
        (b"order   ", K::OrderKeyword),
        (b"by      ", K::ByKeyword),
        (b"start   ", K::StartKeyword),
        (b"at      ", K::AtKeyword),
        (b"var     ", K::VarKeyword),
        (b"return  ", K::ReturnKeyword),
        (b"measure ", K::MeasureKeyword),
        (b"column  ", K::ColumnKeyword),
        (b"table   ", K::TableKeyword),
        (b"function", K::FunctionKeyword),
        (b"with    ", K::WithKeyword),
        (b"visual  ", K::VisualKeyword),
        (b"shape   ", K::ShapeKeyword),
        (b"axis    ", K::AxisKeyword),
        (b"group   ", K::GroupKeyword),
        (b"total   ", K::TotalKeyword),
        (b"densify ", K::DensifyKeyword),
        (b"in      ", K::InKeyword),
        (b"not     ", K::NotKeyword),
    ];
    let mut words = [0; 32];
    let mut kinds = [K::IdentifierToken; 32];
    let mut i = 0;
    while i < entries.len() {
        let (bytes, kind) = entries[i];
        let word = u64::from_le_bytes(*bytes);
        let slot = keyword_slot(word);
        assert!(words[slot] == 0, "keyword hash collision");
        words[slot] = word;
        kinds[slot] = kind;
        i += 1;
    }
    (words, kinds)
};
