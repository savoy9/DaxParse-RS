//! Layout for whole, retained DAX documents. No model or built-in function catalog.
#![no_std]

extern crate alloc;

mod layout;
mod names;
mod trivia;

use alloc::{string::String, vec::Vec};
use core::fmt;
use dax_core::{Diagnostic, Document, Severity, parse};

/// Width counts Unicode scalars, excluding any host language indentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatOptions {
    pub line_width: usize,
    /// `SUM(x)` instead of `SUM ( x )`.
    pub compact_parentheses: bool,
    /// Break before rather than after a separating comma.
    pub leading_commas: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            line_width: 100,
            compact_parentheses: false,
            leading_commas: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum FormatError {
    /// Original diagnostics in source order, with UTF-8 byte spans.
    Syntax(Vec<Diagnostic>),
    /// The proposed text did not round-trip. No partial output is returned.
    Validation,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Syntax(_) => "DAX contains syntax errors",
            Self::Validation => "formatted DAX failed round-trip validation",
        })
    }
}

impl core::error::Error for FormatError {}

/// Format without modifying `doc`. Preferred spellings match whole callee names
/// case-insensitively; document-defined functions always take precedence.
///
/// ```
/// use dax_core::Document;
/// use dax_format::format;
/// let doc = Document::parse("sum(T[C])".into(), Default::default()).unwrap();
/// assert_eq!(format(&doc, Default::default(), &["SUM"]).unwrap(), "SUM ( T[C] )");
/// ```
pub fn format(
    doc: &Document,
    options: FormatOptions,
    known_functions: &[&str],
) -> Result<String, FormatError> {
    if !doc.is_valid() {
        return Err(FormatError::Syntax(doc.diagnostics().to_vec()));
    }
    let words = names::words(doc, known_functions);
    let output = layout::render(doc, options, &words);
    validate(doc, &words, &output)?;
    Ok(output)
}

fn validate(doc: &Document, words: &[names::Word<'_>], output: &str) -> Result<(), FormatError> {
    if output.len() > u32::MAX as usize {
        return Err(FormatError::Validation);
    }
    let parsed = parse(output, doc.options());
    let input = doc.arena();
    if parsed
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error)
        || parsed.tokens.len() != input.tokens.len()
        || !trivia::comments(input, doc.source()).eq(trivia::comments(&parsed, output))
    {
        return Err(FormatError::Validation);
    }
    for (i, (a, b)) in input.tokens.iter().zip(&parsed.tokens).enumerate() {
        if a.kind != b.kind
            || words[i].text != b.span.text(output)
            || !a
                .span
                .text(doc.source())
                .eq_ignore_ascii_case(b.span.text(output))
        {
            return Err(FormatError::Validation);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_rejects_even_parseable_changes() {
        let doc = Document::parse("f(/*note*/[x],1)".into(), Default::default()).unwrap();
        let words = names::words(&doc, &[]);
        for changed in [
            "F(/*note*/[x],1)",
            "f(/*note*/[X],1)",
            "f(/*note*/[x],2)",
            "f([x],/*note*/1)",
            "f(/*other*/[x],1)",
            "f(/*note*/[x],1",
        ] {
            assert_eq!(
                validate(&doc, &words, changed),
                Err(FormatError::Validation)
            );
        }
    }
}
