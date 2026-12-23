use crate::{Diagnostic, MAX_NESTING_DEPTH, ParseArena, ParseOptions, Severity, parse, parse_into};
use crate::{EditError, TextEdit, TextSpan, apply_edits_and_parse_into};
#[cfg(not(target_has_atomic = "ptr"))]
use alloc::rc::Rc as Shared;
#[cfg(target_has_atomic = "ptr")]
use alloc::sync::Arc as Shared;
use alloc::{string::String, vec::Vec};
use core::fmt;

/// A replacement independent of a live view. Only raw ranges rebind on update.
#[derive(Debug, Clone)]
pub struct Edit {
    span: TextSpan,
    replacement: String,
    owner: Option<(Shared<()>, u64)>,
    protected: Option<TextSpan>,
}

impl Edit {
    pub fn raw(span: TextSpan, replacement: impl Into<String>) -> Self {
        Self {
            span,
            replacement: replacement.into(),
            owner: None,
            protected: None,
        }
    }
    fn effective(&self) -> bool {
        self.span.length != 0 || !self.replacement.is_empty()
    }
}

#[cfg(feature = "_bindings")]
pub fn guarded_edit(span: TextSpan, replacement: String, protected: TextSpan) -> Edit {
    Edit {
        protected: Some(protected),
        ..Edit::raw(span, replacement)
    }
}

/// Operational errors are separate from recoverable DAX diagnostics.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DocumentError {
    StaleRevision,
    ForeignDocument,
    Conflict,
    UnsupportedSplice,
    InvalidRange,
    InvalidOptions,
    LimitExceeded,
    SyntaxRejected(Vec<Diagnostic>),
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::StaleRevision => "edit belongs to an expired revision",
            Self::ForeignDocument => "edit belongs to another document",
            Self::Conflict => "conflicting document edits",
            Self::UnsupportedSplice => "cannot safely splice this list",
            Self::InvalidRange => "invalid source position or range",
            Self::InvalidOptions => "document depth must be in 0..=256",
            Self::LimitExceeded => "document size or revision limit exceeded",
            Self::SyntaxRejected(_) => "DAX contains syntax errors",
        })
    }
}

impl core::error::Error for DocumentError {}

impl From<EditError> for DocumentError {
    fn from(value: EditError) -> Self {
        match value {
            EditError::Overlap => Self::Conflict,
            EditError::OutputTooLarge => Self::LimitExceeded,
            _ => Self::InvalidRange,
        }
    }
}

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
    identity: Shared<()>,
    source: String,
    arena: ParseArena,
    options: ParseOptions,
    revision: u64,
}

#[cfg(feature = "_bindings")]
#[derive(Clone, Debug)]
pub struct Revision(Shared<()>, u64);

#[cfg(feature = "_bindings")]
impl Revision {
    pub fn of(doc: &Document) -> Self {
        Self(doc.identity.clone(), doc.revision)
    }

    pub fn check(&self, doc: &Document) -> Result<(), DocumentError> {
        if !Shared::ptr_eq(&self.0, &doc.identity) {
            Err(DocumentError::ForeignDocument)
        } else if self.1 != doc.revision {
            Err(DocumentError::StaleRevision)
        } else {
            Ok(())
        }
    }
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
            identity: Shared::new(()),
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

    pub(crate) fn propose(
        &self,
        span: TextSpan,
        replacement: String,
        protected: Option<TextSpan>,
    ) -> Edit {
        Edit {
            span,
            replacement,
            protected,
            owner: Some((self.identity.clone(), self.revision)),
        }
    }

    /// Validate the whole original-coordinate transaction before replacing the parse.
    pub fn apply_edits(&mut self, edits: &[Edit]) -> Result<(), DocumentError> {
        for e in edits {
            if let Some((owner, revision)) = &e.owner {
                if !Shared::ptr_eq(owner, &self.identity) {
                    return Err(DocumentError::ForeignDocument);
                }
                if *revision != self.revision {
                    return Err(DocumentError::StaleRevision);
                }
            }
            crate::rewrite::checked_end(&self.source, e.span)?;
        }
        let active = edits.iter().filter(|e| e.effective());
        if active.clone().next().is_none() {
            return Ok(());
        }
        if edits.len() > 1 && active.clone().any(|e| e.protected.is_some()) {
            // A splice reserves its entire list. Zero-width insertions sort
            // before a list at the same start, outside its delimiters.
            let mut spans = active
                .clone()
                .map(|e| {
                    let span = e.protected.unwrap_or(e.span);
                    (span.start, span.end(), 0)
                })
                .collect();
            crate::rewrite::sort_keys(&mut spans);
            if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
                return Err(DocumentError::Conflict);
            }
        }
        let next = self
            .revision
            .checked_add(1)
            .ok_or(DocumentError::LimitExceeded)?;
        let mut output = String::new();
        let patches = active.map(|e| TextEdit {
            span: e.span,
            replacement: &e.replacement,
        });
        if let [edit] = edits {
            let single = TextEdit {
                span: edit.span,
                replacement: &edit.replacement,
            };
            apply_edits_and_parse_into(
                &self.source,
                &[single],
                self.options,
                &mut self.arena,
                &mut output,
            )?;
        } else {
            let batch: Vec<_> = patches.collect();
            apply_edits_and_parse_into(
                &self.source,
                &batch,
                self.options,
                &mut self.arena,
                &mut output,
            )?;
        }
        self.source = output;
        self.revision = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_never_reparse() {
        use crate::{
            parser::PARSES,
            syntax::{Call, ReferenceUse},
        };
        PARSES.set(0);
        let doc = Document::parse("VAR x=1 RETURN F(x)".into(), Default::default()).unwrap();
        assert_eq!(PARSES.get(), 1);
        for _ in 0..10 {
            let call = doc.root().walk::<Call>().named("F").next().unwrap();
            assert!(
                call.walk::<ReferenceUse>()
                    .named("x")
                    .next()
                    .unwrap()
                    .declaration()
                    .is_some()
            );
            assert_eq!(doc.references().len(), 2);
            assert!(doc.token_at(0).is_ok() && doc.is_valid() && doc.diagnostics().is_empty());
        }
        assert_eq!(PARSES.get(), 1);
    }

    #[test]
    fn revision_never_wraps() {
        let mut doc = Document::parse("1".into(), Default::default()).unwrap();
        doc.revision = u64::MAX;
        assert_eq!(doc.update("2".into()), Err(DocumentError::LimitExceeded));
        assert_eq!(doc.source(), "1");
    }
}
