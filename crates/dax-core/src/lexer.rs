use crate::{
    DiagCode as D, Diagnostic, DiagnosticOwner, ParseArena, TextSpan, Token, TokenId,
    TokenKind as K, TokenState, Trivia, TriviaKind as T,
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
    let end = u32::try_from(source.len()).expect("source exceeds the arena byte range");
    arena.clear();
    // A candidate's UTF-16 length cannot exceed its UTF-8 byte length.
    let limit = options.max_candidate_len.max(0);
    if source.len() <= limit as usize {
        scan_elements::<false>(source, options, arena);
    } else {
        scan_elements::<true>(source, options, arena);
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
        None,
        false,
    );
    if arena.trivia.last().is_some_and(|t| t.contains_diagnostics) {
        arena.tokens[owner].contains_diagnostics = true;
    }
}

fn scan_elements<const LIMITED: bool>(source: &str, options: LexOptions, arena: &mut ParseArena) {
    let mut start = 0;
    let mut split = None;
    let max_elements = options.max_elements.max(0) as usize;
    arena.reserve_lex(source.len(), max_elements);
    while start < source.len() {
        let mut candidate = Candidate::<LIMITED>::new(source, start, options.max_candidate_len);
        let mut kind = if arena.tokens.len() + arena.trivia.len() >= max_elements {
            candidate.terminal(D::ElementCountExceeded)
        } else {
            candidate.scan()
        };
        if LIMITED && candidate.remaining < 0 {
            kind = candidate.terminal(D::CandidateLengthExceeded);
        }
        let span = TextSpan::bounds(start as u32, candidate.pos as u32);
        let error = candidate.error;
        let owner = match kind {
            Element::Trivia(kind) => {
                let id = arena.trivia.len() as u32;
                arena.trivia.push(Trivia {
                    span,
                    kind,
                    terminated: error.is_none(),
                    owns_diagnostics: error.is_some(),
                    contains_diagnostics: error.is_some(),
                });
                if candidate.line_break {
                    split.get_or_insert(id + 1);
                }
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
        start = candidate.pos;
    }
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
    let leading_start = if arena.tokens.is_empty() {
        0
    } else {
        split.unwrap_or(trailing_start)
    };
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

const OTHER: u8 = 0;
const SPACE: u8 = 1;
const EOL: u8 = 2;
const LETTER: u8 = 3;
const DIGIT: u8 = 4;
const UNICODE: u8 = 5;

const CLASS: [u8; 256] = {
    let mut table = [OTHER; 256];
    let mut i = 0;
    while i < table.len() {
        table[i] = match i as u8 {
            b' ' | b'\t' | 0x0b | 0x0c => SPACE,
            b'\r' | b'\n' => EOL,
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => LETTER,
            b'0'..=b'9' => DIGIT,
            0x80..=0xff => UNICODE,
            _ => OTHER,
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

enum Element {
    Token(K),
    Trivia(T),
}

struct Candidate<'s, const LIMITED: bool> {
    text: &'s str,
    pos: usize,
    remaining: i32,
    line_break: bool,
    error: Option<D>,
}

impl<'s, const LIMITED: bool> Candidate<'s, LIMITED> {
    fn new(text: &'s str, start: usize, limit: i32) -> Self {
        Self {
            text,
            pos: start,
            remaining: limit.max(0),
            line_break: false,
            error: None,
        }
    }

    #[cold]
    #[inline(never)]
    fn terminal(&mut self, code: D) -> Element {
        self.error = Some(code);
        self.pos = self.text.len();
        Element::Token(K::BadToken)
    }

    fn unicode(&self) -> char {
        self.text[self.pos..].chars().next().unwrap()
    }

    fn advance_unicode(&mut self, c: char) {
        self.pos += c.len_utf8();
        if LIMITED {
            self.remaining -= c.len_utf16() as i32;
        }
    }

    fn advance_ascii(&mut self, count: usize) {
        self.pos += count;
        if LIMITED {
            self.remaining -= count as i32;
        }
    }

    fn rest(&self) -> &'s [u8] {
        // Stop every scanner on overflow, even for an unclosed nested comment.
        // The outer loop replaces the provisional result with terminal recovery.
        if LIMITED && self.remaining < 0 {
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
        let end = if LIMITED {
            bytes.len().min(self.remaining.max(0) as usize + 1)
        } else {
            bytes.len()
        };
        let count = prefix_len(&bytes[..end], |word| word | stop(word), keep);
        self.pos += count;
        if LIMITED {
            self.remaining = (i64::from(self.remaining) - count as i64) as i32;
        }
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

    fn scan(&mut self) -> Element {
        let start = self.pos;
        let b = self.text.as_bytes()[start];
        let class = CLASS[b as usize];
        if class == UNICODE {
            let c = self.unicode();
            self.advance_unicode(c);
            return match c {
                '\u{feff}' if start == 0 => Element::Trivia(T::ByteOrderMarkTrivia),
                c if unicode_horizontal(c) => self.whitespace(),
                c if eol(c) => {
                    self.line_break = true;
                    Element::Trivia(T::EndOfLineTrivia)
                }
                _ => self.unrecognized(),
            };
        }
        self.advance_ascii(1);
        match class {
            SPACE => self.whitespace(),
            EOL => {
                if b == b'\r' {
                    self.take(b'\n');
                }
                self.line_break = true;
                Element::Trivia(T::EndOfLineTrivia)
            }
            DIGIT => self.number(false),
            LETTER => {
                if matches!(b, b'd' | b'D') && matches!(self.rest(), [b't' | b'T', b'"', ..]) {
                    self.advance_ascii(2);
                    return self.delimited(b'"', K::DateLiteralToken, D::UnterminatedDateLiteral);
                }
                self.consume_ascii(|b| matches!(CLASS[b as usize], LETTER | DIGIT));
                Element::Token(keyword(&self.text[start..self.pos]))
            }
            _ => self.punctuation(b),
        }
    }

    fn whitespace(&mut self) -> Element {
        while let Some(&b) = self.rest().first() {
            match CLASS[b as usize] {
                SPACE => self.skip_ascii(
                    |word| {
                        // Exact equality per byte: unlike matches_byte, no cross-lane
                        // borrow is allowed when complementing the result.
                        let low = word & !HIGH;
                        let eq = |b| !((low ^ repeat(b)) + repeat(0x7f));
                        !(eq(b' ') | eq(b'\t') | eq(0x0b) | eq(0x0c))
                    },
                    |b| CLASS[b as usize] == SPACE,
                ),
                UNICODE => {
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
            b'[' => {
                return self.delimited(
                    b']',
                    K::BracketedIdentifierToken,
                    D::UnterminatedBracketedIdentifier,
                );
            }
            b'.' if self.rest().first().is_some_and(u8::is_ascii_digit) => {
                return self.number(true);
            }
            b'(' => K::OpenParenToken,
            b')' => K::CloseParenToken,
            b'{' => K::OpenBraceToken,
            b'}' => K::CloseBraceToken,
            b',' => K::CommaToken,
            b'.' => K::DotToken,
            b'@' => K::AtToken,
            b':' => K::ColonToken,
            b'+' => K::PlusToken,
            b'-' => K::MinusToken,
            b'*' => K::StarToken,
            b'/' => K::SlashToken,
            b'^' => K::CaretToken,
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
                self.line_break |= CLASS[b as usize] == EOL;
            }
        }
        self.error = Some(D::UnterminatedDelimitedComment);
        Element::Trivia(T::DelimitedCommentTrivia)
    }
}

pub(crate) fn keyword(text: &str) -> K {
    let bytes = text.as_bytes();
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
    match &(word | 0x2020_2020_2020_2020).to_le_bytes() {
        b"define  " => K::DefineKeyword,
        b"evaluate" => K::EvaluateKeyword,
        b"order   " => K::OrderKeyword,
        b"by      " => K::ByKeyword,
        b"start   " => K::StartKeyword,
        b"at      " => K::AtKeyword,
        b"var     " => K::VarKeyword,
        b"return  " => K::ReturnKeyword,
        b"measure " => K::MeasureKeyword,
        b"column  " => K::ColumnKeyword,
        b"table   " => K::TableKeyword,
        b"function" => K::FunctionKeyword,
        b"with    " => K::WithKeyword,
        b"visual  " => K::VisualKeyword,
        b"shape   " => K::ShapeKeyword,
        b"axis    " => K::AxisKeyword,
        b"group   " => K::GroupKeyword,
        b"total   " => K::TotalKeyword,
        b"densify " => K::DensifyKeyword,
        b"in      " => K::InKeyword,
        b"not     " => K::NotKeyword,
        _ => K::IdentifierToken,
    }
}
