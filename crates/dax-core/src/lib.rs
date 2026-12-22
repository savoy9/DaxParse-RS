//! Flat storage for lossless DAX syntax. Text lives in the caller's UTF-8 source.
#![no_std]

extern crate alloc;

mod arena;
mod document;
mod documentation;
mod facts;
mod kinds;
mod lexer;
mod navigation;
mod parser;
mod positions;
mod references;
mod rewrite;
pub mod syntax;
mod views;

pub use arena::*;
pub use document::{Document, DocumentError, Edit};
pub use documentation::*;
pub use facts::*;
pub use kinds::*;
pub use lexer::{LexOptions, lex, lex_into};
pub use parser::{
    ParseOptions, ReducedReferences, apply_edits_and_parse_into, parse, parse_into, validate_into,
};
pub use positions::*;
pub use references::{Reference, ReferenceKind};
pub use rewrite::*;
pub use views::*;

pub const MAX_NESTING_DEPTH: u32 = 256;
pub const MAX_LEXICAL_ELEMENTS: u32 = 1_000_000;
/// Maximum length of one candidate in UTF-16 code units, not bytes or scalars.
pub const MAX_CANDIDATE_LENGTH: u32 = 1_048_576;

const _: () = {
    use core::mem::size_of;
    assert!(size_of::<TokenKind>() == 1);
    assert!(size_of::<TokenState>() == 1);
    assert!(size_of::<TriviaKind>() == 1);
    assert!(size_of::<SourceKind>() == 1);
    assert!(size_of::<NodeKind>() == 2);
    assert!(size_of::<DiagCode>() == 1);
    assert!(size_of::<Severity>() == 1);
    assert!(size_of::<TextSpan>() == 8);
    assert!(size_of::<NodeId>() == 4);
    assert!(size_of::<TokenId>() == 4);
    assert!(size_of::<TaggedChild>() == 4);
    assert!(size_of::<Token>() == 20);
    assert!(size_of::<Trivia>() == 12);
    assert!(size_of::<Node>() == 20);
    assert!(size_of::<Diagnostic>() == 12);
    assert!(size_of::<DiagnosticOwner>() == 8);
    assert!(size_of::<ParseArena>() == 25 * size_of::<usize>());
};
