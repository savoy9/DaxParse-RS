use crate::{ParseArena, Stream, Utf16Mapper};
use dax_core::{ParseOptions, SourceKind, TokenId, TokenKind, TokenState, parse};
use std::collections::HashSet;

mod cases;

struct Snapshot {
    tree: &'static str,
    diagnostics: &'static [(&'static str, u8, i32, i32)],
}

pub(super) struct Case {
    id: &'static str,
    source: &'static str,
    kind: SourceKind,
    leading_equals: bool,
    // Byte offset, decimal width, suffix kind and width in the raw lexer.
    split: (u32, u32, TokenKind, u32),
    baseline: Snapshot,
    control: Snapshot,
}

#[derive(Default)]
pub(crate) struct DottedCases(HashSet<&'static str>);

impl DottedCases {
    pub(super) fn record(&mut self, id: &str) -> Option<&'static Case> {
        let case = cases::CASES.iter().find(|case| case.id == id)?;
        assert!(self.0.insert(case.id), "{id}: duplicate dotted case");
        Some(case)
    }

    pub(crate) fn finish(self) {
        assert_eq!(self.0.len(), cases::CASES.len(), "missing dotted case");
    }
}

impl Case {
    pub(super) fn check_identity(&self, source: &str, kind: SourceKind, leading: u8, depth: i32) {
        let id = self.id;
        assert_eq!(kind, self.kind, "{id}: source kind");
        assert_eq!(leading, self.leading_equals as u8, "{id}: leading =");
        assert_eq!(depth, 256, "{id}: depth");
        assert_eq!(source, self.source, "{id}: source");
    }

    pub(super) fn check_trees(
        &self,
        expected: &str,
        actual: &str,
        tree: &ParseArena,
        units: &Utf16Mapper<'_>,
        stream: &mut Stream<'_>,
    ) {
        let id = self.id;
        assert_eq!(expected, self.baseline.tree, "{id}: pinned tree");
        assert_eq!(stream.int(), self.baseline.diagnostics.len() as i32, "{id}");
        for &diagnostic in self.baseline.diagnostics {
            let entry = (stream.text(), stream.byte(), stream.int(), stream.int());
            assert_eq!(entry, diagnostic, "{id}: pinned diagnostic");
        }
        assert_eq!(actual, self.baseline.tree, "{id}: dotted tree");
        self.baseline.check_diagnostics(id, tree, units);

        // The equal-width identifier control applies only to the edited source.
        let mut source = self.source.to_owned();
        let digit = self.split.0 as usize + 1;
        source.replace_range(digit..digit + 1, "X");
        let control = parse(
            &source,
            ParseOptions {
                source_kind: self.kind,
                allow_leading_equals: self.leading_equals,
                ..Default::default()
            },
        );
        assert_eq!(
            super::render(&control, units),
            self.control.tree,
            "{id}: control"
        );
        self.control.check_diagnostics(id, &control, units);
    }

    pub(super) fn check_pair(&self, tree: &ParseArena, lexical: &ParseArena) {
        let id = self.id;
        let (start, width, suffix, len) = self.split;
        let i = lexical
            .tokens
            .iter()
            .position(|t| t.span.start == start)
            .unwrap();
        let mut leaves = tree
            .descendant_tokens(tree.root().unwrap(), true)
            .filter(|t| tree.tokens[t.index()].span.length != 0)
            .skip(i);
        for (index, kind, offset, length) in [
            (i, TokenKind::DecimalLiteralToken, start, width),
            (i + 1, suffix, start + width, len),
        ] {
            let t = lexical.tokens[index];
            assert_eq!(
                (t.kind, t.span.start, t.span.length),
                (kind, offset, length),
                "{id}"
            );
            assert_eq!(t.state, TokenState::Terminated, "{id}");
            let (before, after) = lexical.trivia(TokenId::new(index as u32).unwrap());
            let (leading, trailing) = tree.trivia(leaves.next().unwrap());
            let key = |v: &dax_core::Trivia| (v.kind, v.span, v.terminated);
            assert!(
                before.iter().map(key).eq(leading.iter().map(key)),
                "{id}: leading"
            );
            assert!(
                after.iter().map(key).eq(trailing.iter().map(key)),
                "{id}: trailing"
            );
        }
    }
}

impl Snapshot {
    fn check_diagnostics(&self, id: &str, tree: &ParseArena, units: &Utf16Mapper<'_>) {
        let diagnostics = tree.diagnostics().map(|d| {
            let (start, len) = units.span_to_utf16(d.span).unwrap();
            (d.code.as_str(), d.severity as u8, start as i32, len as i32)
        });
        assert_eq!(diagnostics.collect::<Vec<_>>(), self.diagnostics, "{id}");
    }
}

#[cfg(test)]
mod tests {
    use super::{Case, cases::CASES};
    use crate::{ParseArena, Stream, parser};

    fn record(case: &Case) -> Vec<u8> {
        fn text(bytes: &mut Vec<u8>, s: &str) {
            bytes.extend((s.len() as i32).to_le_bytes());
            bytes.extend(s.as_bytes());
        }
        let mut bytes = vec![case.kind as u8, case.leading_equals as u8];
        bytes.extend(256i32.to_le_bytes());
        text(&mut bytes, case.source);
        text(&mut bytes, case.baseline.tree);
        bytes.extend((case.baseline.diagnostics.len() as i32).to_le_bytes());
        for &(code, severity, start, length) in case.baseline.diagnostics {
            text(&mut bytes, code);
            bytes.push(severity);
            bytes.extend(start.to_le_bytes());
            bytes.extend(length.to_le_bytes());
        }
        bytes
    }

    fn replay(id: &str, bytes: &[u8]) {
        let mut stream = Stream(bytes);
        assert!(!parser::compare(
            &mut stream,
            id,
            &mut ParseArena::default(),
            &mut ParseArena::default(),
            &mut parser::DottedCases::default(),
        ));
        assert!(stream.0.is_empty());
    }

    #[test]
    fn seeded_calls_and_recovery_match_the_pinned_baselines() {
        for case in CASES {
            replay(case.id, &record(case));
        }
    }

    #[test]
    fn tracked_seeds_require_the_original_input_and_snapshot() {
        let case = &CASES[0];
        let bytes = record(case);
        replay("fuzz-47", &bytes);
        // Kind, leading equals, depth, source, baseline tree and last diagnostic.
        for offset in [0, 1, 2, 10, 14 + case.source.len(), bytes.len() - 1] {
            let mut changed = bytes.clone();
            changed[offset] ^= 1;
            assert!(std::panic::catch_unwind(|| replay(case.id, &changed)).is_err());
        }
    }

    #[test]
    fn a_duplicate_cannot_replace_another_seed() {
        let mut cases = parser::DottedCases::default();
        cases.record(CASES[0].id).unwrap();
        assert!(std::panic::catch_unwind(move || cases.record(CASES[0].id)).is_err());
    }
}
