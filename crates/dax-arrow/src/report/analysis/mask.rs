use super::{Cache, FingerprintFields, ParseArena};
use dax_analysis::{
    FingerprintError::{self, LimitExceeded, UnsupportedSyntax},
    LiteralInspection,
};
use dax_core::{SourceKind, TokenKind as K};

/// Merge the walk's literal spans with comment trivia in original byte order.
/// The worker's scratch buffer is published only after the entire walk succeeds.
pub(super) fn read<'a>(
    fields: FingerprintFields,
    cache: &Cache,
    tree: &'a ParseArena,
    source: &'a str,
    kind: SourceKind,
    text: &mut String,
) -> Result<LiteralInspection<'a>, FingerprintError> {
    text.clear();
    let mut cursor = 0;
    let mut comments = tree
        .trivia
        .iter()
        .filter(|t| t.kind.is_comment_trivia())
        .peekable();
    let mut copy_until = |text: &mut String, mut start: usize, end: usize| {
        while let Some(t) = comments.next_if(|t| (t.span.start as usize) < end) {
            push(text, &source[start..t.span.start as usize])?;
            start = t.span.end() as usize;
            if !text.is_empty()
                && !text.ends_with(char::is_whitespace)
                && start < source.len()
                && !source[start..].starts_with(char::is_whitespace)
            {
                push(text, " ")?;
            }
        }
        push(text, &source[start..end])
    };
    let products = fields.read_with_literals(cache, tree, source, kind, |token| {
        let marker = match token.kind {
            K::StringLiteralToken => "<string>",
            K::IntegerLiteralToken | K::DecimalLiteralToken | K::ScientificLiteralToken => {
                "<number>"
            }
            K::DateLiteralToken => "<datetime>",
            _ => return Err(UnsupportedSyntax),
        };
        copy_until(text, cursor, token.span.start as usize)?;
        push(text, marker)?;
        cursor = token.span.end() as usize;
        Ok(())
    })?;
    copy_until(text, cursor, source.len())?;
    Ok(products)
}

fn push(text: &mut String, value: &str) -> Result<(), FingerprintError> {
    text.try_reserve(value.len()).map_err(|_| LimitExceeded)?;
    text.push_str(value);
    Ok(())
}
