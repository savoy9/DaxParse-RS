use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Unsupported,
    AmbiguousPlacement,
    Unverified,
    InvalidDocument,
    InvalidIdentifier,
    NotLocal,
    Duplicate,
    Capture,
    AmbiguousBinding,
}

#[derive(Debug)]
pub struct Refusal {
    pub reason: Reason,
    pub span: TextSpan,
}

#[derive(Debug)]
pub struct Change {
    pub span: TextSpan,
    pub replacement: String,
}

pub(super) type Candidate = Result<Vec<Change>, Refusal>;

#[derive(Debug)]
pub enum Decision {
    Proposed(Proposal),
    Refused(Refusal),
}

impl Decision {
    pub(super) fn bind(doc: &Document, result: Candidate) -> Self {
        match result {
            Ok(changes) => Self::Proposed(Proposal {
                revision: Revision::of(doc),
                changes,
            }),
            Err(r) => Self::Refused(r),
        }
    }
}

#[derive(Debug)]
pub struct Proposal {
    revision: Revision,
    changes: Vec<Change>,
}

impl Proposal {
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }
    pub fn apply(&self, doc: &mut Document) -> Result<(), DocumentError> {
        self.revision.check(doc)?;
        let edits: Vec<_> = self
            .changes
            .iter()
            .map(|c| dax_core::syntax::bindings::bound_edit(doc, c.span, c.replacement.clone()))
            .collect();
        doc.apply_edits(&edits)
    }
}

#[cfg(feature = "_bindings")]
pub fn pack(candidate: Candidate, span: impl Fn(TextSpan) -> (u32, u32)) -> Vec<String> {
    match candidate {
        Ok(changes) => {
            let mut out = vec![String::new()];
            for c in changes {
                let (start, len) = span(c.span);
                out.extend([start.to_string(), len.to_string(), c.replacement]);
            }
            out
        }
        Err(r) => {
            let (start, len) = span(r.span);
            vec![
                format!("{:?}", r.reason),
                start.to_string(),
                len.to_string(),
            ]
        }
    }
}
