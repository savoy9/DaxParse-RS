use crate::{TokenKind as K, TriviaKind as T};
use alloc::string::String;

impl K {
    pub fn is_keyword(self) -> bool {
        (K::DefineKeyword as u8..=K::NotKeyword as u8).contains(&(self as u8))
    }

    pub fn is_literal(self) -> bool {
        matches!(
            self,
            K::IntegerLiteralToken
                | K::DecimalLiteralToken
                | K::ScientificLiteralToken
                | K::DateLiteralToken
                | K::StringLiteralToken
        )
    }

    pub fn is_identifier(self) -> bool {
        matches!(
            self,
            K::IdentifierToken | K::BracketedIdentifierToken | K::QuotedIdentifierToken
        )
    }

    pub fn is_binary_operator(self) -> bool {
        self.binary_precedence() != 0
    }

    pub fn is_prefix_unary_operator(self) -> bool {
        matches!(
            self,
            K::PlusToken | K::MinusToken | K::NotKeyword | K::AtToken
        )
    }

    pub fn is_right_associative(self) -> bool {
        self == K::CaretToken
    }

    /// Smaller positive values bind more tightly; zero means not binary.
    pub fn binary_precedence(self) -> u8 {
        use K::*;
        match self {
            CaretToken => 2,
            StarToken | SlashToken => 4,
            PlusToken | MinusToken => 5,
            AmpersandToken => 6,
            EqualsToken
            | StrictEqualsToken
            | NotEqualsToken
            | LessThanToken
            | LessThanOrEqualsToken
            | GreaterThanToken
            | GreaterThanOrEqualsToken
            | InKeyword => 7,
            AndAndToken => 9,
            OrOrToken => 10,
            _ => 0,
        }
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
    for c in text.chars() {
        if c == close {
            result.push(c);
        }
        result.push(c);
    }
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
