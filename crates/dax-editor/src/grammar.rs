use super::*;
pub use dax_core::syntax::bindings::Expected;
use dax_core::{ParseOptions, TriviaKind, syntax::bindings::frontier};

#[derive(Debug)]
pub struct Expectations {
    pub can_terminate: bool,
    pub items: Vec<Expected>,
}

impl Cursor {
    /// To replace a token, ask again at its start; the suffix is never parsed.
    pub fn expectations(&self, doc: &Document) -> Result<Fact<Expectations>, DocumentError> {
        self.revision.check(doc)?;
        Ok(at(doc.arena(), doc.source(), doc.options(), self.byte))
    }
}

pub(super) fn at(
    tree: &ParseArena,
    source: &str,
    options: ParseOptions,
    byte: u32,
) -> Fact<Expectations> {
    #[cfg(test)]
    tests::PREFIX_PARSES.set(tests::PREFIX_PARSES.get() + 1);
    let (mut items, can_terminate, damaged) = frontier(&source[..byte as usize], options);
    let mut confidence = if damaged {
        if items.is_empty() {
            Confidence::Unavailable
        } else {
            Confidence::Partial
        }
    } else {
        Confidence::Complete
    };
    let comment = tree.trivia.iter().any(|t| {
        t.kind.is_comment_trivia()
            && t.span.start < byte
            && (byte < t.span.end()
                || byte == t.span.end()
                    && (!t.terminated || t.kind != TriviaKind::DelimitedCommentTrivia))
    });
    if comment {
        items.clear();
        confidence = Confidence::Complete;
    } else if let Some(id) = neighbors(tree, byte)[0] {
        let t = tree.tokens[id.index()];
        if byte < t.span.end() || t.state == TokenState::Unterminated && byte == t.span.end() {
            if t.kind.is_literal() {
                items.clear();
                confidence = Confidence::Complete;
            } else if matches!(
                t.kind,
                K::QuotedIdentifierToken | K::BracketedIdentifierToken
            ) {
                let role = if t.kind == K::QuotedIdentifierToken {
                    "QuotedName"
                } else {
                    "BracketedName"
                };
                items = vec![Expected {
                    role,
                    spelling: None,
                }];
                confidence = Confidence::Complete;
            }
        }
        if t.state == TokenState::TerminalRecovery {
            confidence = Confidence::Unavailable;
            items.clear();
        }
    }
    Fact {
        confidence,
        value: Expectations {
            can_terminate,
            items,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        pub(super) static PREFIX_PARSES: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn batch_recovery_skips_the_frontier() {
        for n in [4_000, 8_000] {
            let doc = Document::parse(
                "EVALUATE {1 + }\n".repeat(n),
                ParseOptions {
                    source_kind: dax_core::SourceKind::Query,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(doc.diagnostics().len(), n);
            let mut editor = Editor::new(&doc);
            PREFIX_PARSES.set(0);
            for i in 0..doc.diagnostics().len() {
                let detail = editor.explain_recovery(&doc, i, true).unwrap();
                assert!(!detail.hint.is_empty());
                assert!(detail.grouped.is_empty());
            }
            assert_eq!(PREFIX_PARSES.get(), 0);
            editor.explain(&doc, n - 1, true).unwrap();
            assert_eq!(PREFIX_PARSES.get(), 1);
        }
    }
}
