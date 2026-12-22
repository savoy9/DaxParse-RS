use crate::{TokenKind as K, TriviaKind as T, arena::slice};
use alloc::string::String;

// Lexical IDs (unlike CST syntax IDs) can index a single 64-bit set.
const _: () = assert!((K::LambdaArrowToken as u8) < 64);

pub(crate) const fn token_set(kinds: &[K]) -> u64 {
    let mut set = 0;
    let mut i = 0;
    while i < kinds.len() {
        set |= 1 << kinds[i] as u8;
        i += 1;
    }
    set
}

pub(crate) const KEYWORDS: u64 = (1 << (K::NotKeyword as u8 + 1)) - (1 << K::DefineKeyword as u8);
pub(crate) const IDENTIFIERS: u64 = token_set(&[
    K::IdentifierToken,
    K::BracketedIdentifierToken,
    K::QuotedIdentifierToken,
]);
pub(crate) const LITERALS: u64 = token_set(&[
    K::IntegerLiteralToken,
    K::DecimalLiteralToken,
    K::ScientificLiteralToken,
    K::DateLiteralToken,
    K::StringLiteralToken,
]);

impl K {
    #[inline(always)]
    pub(crate) fn in_set(self, set: u64) -> bool {
        (set >> self as u8) & 1 != 0
    }

    pub fn is_keyword(self) -> bool {
        self.in_set(KEYWORDS)
    }

    pub fn is_literal(self) -> bool {
        self.in_set(LITERALS)
    }

    pub fn is_identifier(self) -> bool {
        self.in_set(IDENTIFIERS)
    }

    pub fn is_binary_operator(self) -> bool {
        self.binary_precedence() != 0
    }

    pub fn is_prefix_unary_operator(self) -> bool {
        const PREFIX: u64 = token_set(&[K::PlusToken, K::MinusToken, K::NotKeyword, K::AtToken]);
        self.in_set(PREFIX)
    }

    pub fn is_right_associative(self) -> bool {
        self == K::CaretToken
    }

    /// Smaller positive values bind more tightly; zero means not binary.
    #[inline]
    pub fn binary_precedence(self) -> u8 {
        use K::*;
        const PRECEDENCE: [u8; 64] = {
            let mut p = [0; 64];
            p[CaretToken as usize] = 2;
            p[StarToken as usize] = 4;
            p[SlashToken as usize] = 4;
            p[PlusToken as usize] = 5;
            p[MinusToken as usize] = 5;
            p[AmpersandToken as usize] = 6;
            p[EqualsToken as usize] = 7;
            p[StrictEqualsToken as usize] = 7;
            p[NotEqualsToken as usize] = 7;
            p[LessThanToken as usize] = 7;
            p[LessThanOrEqualsToken as usize] = 7;
            p[GreaterThanToken as usize] = 7;
            p[GreaterThanOrEqualsToken as usize] = 7;
            p[InKeyword as usize] = 7;
            p[AndAndToken as usize] = 9;
            p[OrOrToken as usize] = 10;
            p
        };
        PRECEDENCE[self as usize]
    }

    pub fn fixed_text(self) -> Option<&'static str> {
        // Indexed by lexical wire ID from DefineKeyword through LambdaArrowToken.
        const FIXED: [&str; 45] = [
            "DEFINE", "EVALUATE", "ORDER", "BY", "START", "AT", "VAR", "RETURN", "MEASURE",
            "COLUMN", "TABLE", "FUNCTION", "WITH", "VISUAL", "SHAPE", "AXIS", "GROUP", "TOTAL",
            "DENSIFY", "IN", "NOT", "(", ")", "{", "}", ",", ".", "@", ":", "+", "-", "*", "/",
            "^", "&", "=", "==", "<>", "<", "<=", ">", ">=", "&&", "||", "=>",
        ];
        if self == K::EndOfFileToken {
            return Some("");
        }
        let i = (self as usize).checked_sub(K::DefineKeyword as usize)?;
        FIXED.get(i).copied()
    }
}

impl T {
    pub fn is_trivia(self) -> bool {
        self != T::None
    }
    pub fn is_comment_trivia(self) -> bool {
        matches!(
            self,
            T::SlashSlashCommentTrivia
                | T::DashDashCommentTrivia
                | T::DocumentationCommentTrivia
                | T::DelimitedCommentTrivia
        )
    }
}

pub fn is_valid_bare_identifier(text: &str) -> bool {
    matches!(
        text.as_bytes().first(),
        Some(b'a'..=b'z' | b'A'..=b'Z' | b'_')
    ) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && matches!(
            crate::lexer::keyword(text),
            K::IdentifierToken | K::TotalKeyword
        )
}

fn quote(text: &str, open: char, close: char) -> String {
    let mut result = String::with_capacity(text.len() + 2);
    result.push(open);
    let mut start = 0;
    for (i, delimiter) in text.match_indices(close) {
        let end = i + delimiter.len();
        result.push_str(slice(text, start..end));
        result.push(close);
        start = end;
    }
    result.push_str(slice(text, start..));
    result.push(close);
    result
}
pub fn quote_table_name(text: &str) -> String {
    quote(text, '\'', '\'')
}
pub fn quote_bracketed_name(text: &str) -> String {
    quote(text, '[', ']')
}
pub fn quote_string_literal(text: &str) -> String {
    quote(text, '"', '"')
}
