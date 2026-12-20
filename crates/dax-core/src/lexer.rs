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
    let mut start = 0;
    let mut split = None;
    let max_elements = options.max_elements.max(0) as usize;
    while start < end {
        let mut candidate = Candidate::new(&source[start as usize..], options.max_candidate_len);
        let mut kind = if arena.tokens.len() + arena.trivia.len() >= max_elements {
            candidate.terminal(D::ElementCountExceeded)
        } else {
            candidate.scan(start == 0)
        };
        if candidate.remaining < 0 {
            kind = candidate.terminal(D::CandidateLengthExceeded);
        }
        let span = TextSpan {
            start,
            length: candidate.pos as u32,
        };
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
        start += span.length;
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

fn horizontal(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\x0b' | '\x0c' | '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

pub(crate) fn eol(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

enum Element {
    Token(K),
    Trivia(T),
}

struct Candidate<'s> {
    text: &'s str,
    pos: usize,
    remaining: i32,
    line_break: bool,
    error: Option<D>,
}

impl<'s> Candidate<'s> {
    fn new(text: &'s str, limit: i32) -> Self {
        Self {
            text,
            pos: 0,
            remaining: limit.max(0),
            line_break: false,
            error: None,
        }
    }

    fn terminal(&mut self, code: D) -> Element {
        self.error = Some(code);
        self.pos = self.text.len();
        Element::Token(K::BadToken)
    }

    fn advance(&mut self, c: char) {
        self.pos += c.len_utf8();
        self.remaining -= c.len_utf16() as i32;
    }

    fn advance_ascii(&mut self, count: usize) {
        self.pos += count;
        self.remaining -= count as i32;
    }

    fn rest(&self) -> &'s str {
        // Stop every scanner on overflow, even for an unclosed nested comment.
        // The outer loop replaces the provisional result with terminal recovery.
        if self.remaining < 0 {
            return "";
        }
        &self.text[self.pos..]
    }

    fn take(&mut self, c: char) -> bool {
        if !self.rest().starts_with(c) {
            return false;
        }
        self.advance(c);
        true
    }

    fn consume_while(&mut self, predicate: impl Fn(char) -> bool) {
        while let Some(c) = self.rest().chars().next().filter(|&c| predicate(c)) {
            self.advance(c);
        }
    }

    fn scan(&mut self, first: bool) -> Element {
        let c = self.text.chars().next().unwrap();
        self.advance(c);
        match c {
            '\u{feff}' if first => Element::Trivia(T::ByteOrderMarkTrivia),
            c if horizontal(c) => {
                self.consume_while(horizontal);
                Element::Trivia(T::WhitespaceTrivia)
            }
            c if eol(c) => {
                if c == '\r' {
                    self.take('\n');
                }
                self.line_break = true;
                Element::Trivia(T::EndOfLineTrivia)
            }
            '/' | '-' if self.take(c) => {
                let kind = if c == '-' {
                    T::DashDashCommentTrivia
                } else if self.rest().starts_with('/') {
                    T::DocumentationCommentTrivia
                } else {
                    T::SlashSlashCommentTrivia
                };
                self.consume_while(|ch| !eol(ch));
                Element::Trivia(kind)
            }
            '/' if self.take('*') => self.block_comment(),
            'd' | 'D' if matches!(self.rest().as_bytes(), [b't' | b'T', b'"', ..]) => {
                self.advance_ascii(2);
                self.delimited('"', K::DateLiteralToken, D::UnterminatedDateLiteral)
            }
            '"' => self.delimited('"', K::StringLiteralToken, D::UnterminatedString),
            '\'' => self.delimited(
                '\'',
                K::QuotedIdentifierToken,
                D::UnterminatedQuotedIdentifier,
            ),
            '[' => self.delimited(
                ']',
                K::BracketedIdentifierToken,
                D::UnterminatedBracketedIdentifier,
            ),
            '0'..='9' => self.number(false),
            '.' if self
                .rest()
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit) =>
            {
                self.number(true)
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                self.consume_while(|ch| ch == '_' || ch.is_ascii_alphanumeric());
                Element::Token(keyword(&self.text[..self.pos]))
            }
            _ => Element::Token(self.operator(c)),
        }
    }

    fn operator(&mut self, c: char) -> K {
        match c {
            '(' => K::OpenParenToken,
            ')' => K::CloseParenToken,
            '{' => K::OpenBraceToken,
            '}' => K::CloseBraceToken,
            ',' => K::CommaToken,
            '.' => K::DotToken,
            '@' => K::AtToken,
            ':' => K::ColonToken,
            '+' => K::PlusToken,
            '-' => K::MinusToken,
            '*' => K::StarToken,
            '/' => K::SlashToken,
            '^' => K::CaretToken,
            '&' if self.take('&') => K::AndAndToken,
            '&' => K::AmpersandToken,
            '=' if self.take('=') => K::StrictEqualsToken,
            '=' if self.take('>') => K::LambdaArrowToken,
            '=' => K::EqualsToken,
            '<' if self.take('>') => K::NotEqualsToken,
            '<' if self.take('=') => K::LessThanOrEqualsToken,
            '<' => K::LessThanToken,
            '>' if self.take('=') => K::GreaterThanOrEqualsToken,
            '>' => K::GreaterThanToken,
            '|' if self.take('|') => K::OrOrToken,
            _ => {
                self.error = Some(D::UnrecognizedCharacter);
                K::BadToken
            }
        }
    }

    fn number(&mut self, mut decimal: bool) -> Element {
        self.consume_while(|c| c.is_ascii_digit());
        if !decimal && matches!(self.rest().as_bytes(), [b'.', b'0'..=b'9', ..]) {
            decimal = true;
            self.advance_ascii(1);
            self.consume_while(|c| c.is_ascii_digit());
        }
        let exponent = match self.rest().as_bytes() {
            [b'e' | b'E', b'0'..=b'9', ..] => 1,
            [b'e' | b'E', b'+' | b'-', b'0'..=b'9', ..] => 2,
            _ => 0,
        };
        if exponent > 0 {
            self.advance_ascii(exponent);
            self.consume_while(|c| c.is_ascii_digit());
            Element::Token(K::ScientificLiteralToken)
        } else if decimal {
            Element::Token(K::DecimalLiteralToken)
        } else {
            Element::Token(K::IntegerLiteralToken)
        }
    }

    fn delimited(&mut self, close: char, kind: K, error: D) -> Element {
        while let Some(c) = self.rest().chars().next() {
            if close != '"' && eol(c) {
                break;
            }
            self.advance(c);
            if c == close && !self.take(close) {
                return Element::Token(kind);
            }
        }
        self.error = Some(error);
        Element::Token(kind)
    }

    fn block_comment(&mut self) -> Element {
        let mut depth = 1_u32;
        while let Some(c) = self.rest().chars().next() {
            self.advance(c);
            if c == '/' && self.take('*') {
                depth += 1;
            } else if c == '*' && self.take('/') {
                depth -= 1;
                if depth == 0 {
                    return Element::Trivia(T::DelimitedCommentTrivia);
                }
            } else {
                self.line_break |= eol(c);
            }
        }
        self.error = Some(D::UnterminatedDelimitedComment);
        Element::Trivia(T::DelimitedCommentTrivia)
    }
}

pub(crate) fn keyword(text: &str) -> K {
    if !(2..=8).contains(&text.len()) {
        return K::IdentifierToken;
    }
    let mut spelling = [0; 8];
    let word = &mut spelling[..text.len()];
    word.copy_from_slice(text.as_bytes());
    word.make_ascii_uppercase();
    match &*word {
        b"DEFINE" => K::DefineKeyword,
        b"EVALUATE" => K::EvaluateKeyword,
        b"ORDER" => K::OrderKeyword,
        b"BY" => K::ByKeyword,
        b"START" => K::StartKeyword,
        b"AT" => K::AtKeyword,
        b"VAR" => K::VarKeyword,
        b"RETURN" => K::ReturnKeyword,
        b"MEASURE" => K::MeasureKeyword,
        b"COLUMN" => K::ColumnKeyword,
        b"TABLE" => K::TableKeyword,
        b"FUNCTION" => K::FunctionKeyword,
        b"WITH" => K::WithKeyword,
        b"VISUAL" => K::VisualKeyword,
        b"SHAPE" => K::ShapeKeyword,
        b"AXIS" => K::AxisKeyword,
        b"GROUP" => K::GroupKeyword,
        b"TOTAL" => K::TotalKeyword,
        b"DENSIFY" => K::DensifyKeyword,
        b"IN" => K::InKeyword,
        b"NOT" => K::NotKeyword,
        _ => K::IdentifierToken,
    }
}
