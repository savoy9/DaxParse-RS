use crate::{Diagnostic, MAX_NESTING_DEPTH, ParseArena, ParseOptions, Severity, parse, parse_into};
use alloc::{string::String, vec::Vec};
use core::fmt;

/// Operational errors are separate from recoverable DAX diagnostics.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DocumentError {
    InvalidRange,
    InvalidOptions,
    LimitExceeded,
    SyntaxRejected(Vec<Diagnostic>),
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidRange => "invalid source position or range",
            Self::InvalidOptions => "document depth must be in 0..=256",
            Self::LimitExceeded => "document size or revision limit exceeded",
            Self::SyntaxRejected(_) => "DAX contains syntax errors",
        })
    }
}

impl core::error::Error for DocumentError {}

/// One owned source and its matching, recoverable parse. Views borrow this revision.
///
/// ```
/// use dax_core::Document;
/// let mut doc = Document::parse("1 +".into(), Default::default())?;
/// let before = doc.snapshot();
/// doc.update("1 + 2".into())?;
/// assert!(doc.is_valid() && !before.is_valid());
/// assert_eq!(doc.revision(), 1);
/// # Ok::<(), dax_core::DocumentError>(())
/// ```
#[derive(Debug)]
pub struct Document {
    source: String,
    arena: ParseArena,
    options: ParseOptions,
    revision: u64,
}

impl Document {
    pub fn parse(source: String, options: ParseOptions) -> Result<Self, DocumentError> {
        if !(0..=MAX_NESTING_DEPTH as i32).contains(&options.max_depth) {
            return Err(DocumentError::InvalidOptions);
        }
        Self::check_length(&source)?;
        Ok(Self::new(source, options))
    }

    fn check_length(source: &str) -> Result<(), DocumentError> {
        u32::try_from(source.len())
            .map(|_| ())
            .map_err(|_| DocumentError::LimitExceeded)
    }

    fn new(source: String, options: ParseOptions) -> Self {
        let arena = parse(&source, options);
        Self {
            source,
            arena,
            options,
            revision: 0,
        }
    }

    pub fn into_strict(self) -> Result<Self, DocumentError> {
        if self.is_valid() {
            Ok(self)
        } else {
            Err(DocumentError::SyntaxRejected(self.arena.diagnostics))
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn options(&self) -> ParseOptions {
        self.options
    }

    /// Read-only low-level access; IDs are valid only for this borrow's revision.
    pub fn arena(&self) -> &ParseArena {
        &self.arena
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.arena.diagnostics
    }
    pub fn is_valid(&self) -> bool {
        !self
            .arena
            .diagnostics()
            .any(|d| d.severity == Severity::Error)
    }

    /// Fork into an independent owner at revision zero.
    pub fn snapshot(&self) -> Self {
        Self::new(self.source.clone(), self.options)
    }

    pub fn update(&mut self, source: String) -> Result<(), DocumentError> {
        Self::check_length(&source)?;
        let next = self
            .revision
            .checked_add(1)
            .ok_or(DocumentError::LimitExceeded)?;
        parse_into(&source, self.options, &mut self.arena);
        self.source = source;
        self.revision = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_never_wraps() {
        let mut doc = Document::parse("1".into(), Default::default()).unwrap();
        doc.revision = u64::MAX;
        assert_eq!(doc.update("2".into()), Err(DocumentError::LimitExceeded));
        assert_eq!(doc.source(), "1");
    }
}
