//! Observe the decisions at prefix EOF, up to the first synthetic repair.
//! The ordinary parser instantiates a zero-sized, statically disabled observer.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expected {
    pub role: &'static str,
    pub spelling: Option<&'static str>,
}

impl Expected {
    pub(super) fn fixed(k: K) -> Self {
        Self {
            role: if k.is_keyword() {
                "Keyword"
            } else if k.is_binary_operator() {
                "Operator"
            } else {
                "Punctuation"
            },
            spelling: k.fixed_text(),
        }
    }
}

pub(super) trait Observer {
    const ACTIVE: bool;
    fn add(&mut self, _: Expected) {}
    fn stop(&mut self, _: bool) {}
    fn error(&mut self, _: bool, _: bool) {}
    fn power(&mut self, _: bool) {}
}

impl Observer for () {
    const ACTIVE: bool = false;
}

#[cfg(feature = "_bindings")]
#[derive(Default)]
struct Frontier {
    items: Vec<Expected>,
    sealed: bool,
    damaged: bool,
    power_decided: bool,
}

#[cfg(feature = "_bindings")]
impl Observer for &mut Frontier {
    const ACTIVE: bool = true;
    fn add(&mut self, item: Expected) {
        if !self.sealed && !self.items.contains(&item) {
            self.items.push(item);
        }
    }
    fn stop(&mut self, at_end: bool) {
        if !self.sealed {
            self.sealed = at_end;
            self.damaged |= !at_end;
        }
    }
    fn error(&mut self, at_end: bool, missing: bool) {
        // A consumed error (e.g. a forbidden leading '=') is recovery, not
        // an empty frontier. Preserve real continuations already offered
        // before a repair, such as the member in DEFINE MEASURE T|.
        self.stop(at_end && (missing || !self.items.is_empty()));
    }
    fn power(&mut self, allowed: bool) {
        // Only the innermost right-associative operand gets to decide.
        if !self.power_decided && allowed {
            self.add(Expected::fixed(K::CaretToken));
        }
        self.power_decided = true;
    }
}

#[cfg(feature = "_bindings")]
pub fn frontier(prefix: &str, options: ParseOptions) -> (Vec<Expected>, bool, bool) {
    let mut tree = ParseArena::default();
    crate::lexer::lex_for_parse(prefix, LexOptions::default(), &mut tree, false);
    let lexical_error = tree
        .diagnostics
        .iter()
        .any(|d| d.severity == crate::Severity::Error);
    let mut out = Frontier::default();
    run::<false, false>(prefix, options, &mut tree, None, &mut out);
    let valid = !tree
        .diagnostics
        .iter()
        .any(|d| d.severity == crate::Severity::Error);
    (
        out.items,
        valid,
        lexical_error || out.damaged || !out.sealed && !valid,
    )
}

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    #[inline(always)]
    pub(super) fn offer(&mut self, kinds: &[K]) {
        if O::ACTIVE && self.index == self.eof {
            for &k in kinds {
                self.observer.add(Expected::fixed(k));
            }
        }
    }
    #[inline(always)]
    pub(super) fn words(&mut self, words: &[&'static str]) {
        self.words_at(0, words);
    }
    #[inline(always)]
    pub(super) fn words_at(&mut self, offset: usize, words: &[&'static str]) {
        if O::ACTIVE && self.index + offset == self.eof {
            for &word in words {
                self.observer.add(Expected {
                    role: "ContextualKeyword",
                    spelling: Some(word),
                });
            }
        }
    }
    #[inline(always)]
    pub(super) fn category(&mut self, role: &'static str) {
        if O::ACTIVE && self.index == self.eof {
            self.observer.add(Expected {
                role,
                spelling: None,
            });
        }
    }
    /// Lookahead that would succeed if the missing next token were present.
    #[inline(always)]
    pub(super) fn lookahead(&mut self, role: &'static str) {
        if O::ACTIVE && self.index + 1 == self.eof {
            self.observer.add(Expected {
                role,
                spelling: None,
            });
            self.observer.stop(true);
        }
    }

    #[inline(always)]
    pub(super) fn lookahead_token(&mut self, k: K) {
        if O::ACTIVE && self.index + 1 == self.eof {
            self.observer.add(Expected::fixed(k));
            self.observer.stop(true);
        }
    }
}
