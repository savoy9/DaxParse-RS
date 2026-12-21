use super::*;
use alloc::{string::String, vec};

fn assert_identical(actual: &ParseArena, expected: &ParseArena, source: &str) {
    assert_eq!(actual.tokens, expected.tokens, "{source:?}");
    assert_eq!(actual.trivia, expected.trivia, "{source:?}");
    assert_eq!(actual.nodes, expected.nodes, "{source:?}");
    assert_eq!(actual.children, expected.children, "{source:?}");
    assert_eq!(actual.token_parents, expected.token_parents, "{source:?}");
    assert_eq!(actual.skipped, expected.skipped, "{source:?}");
    assert_eq!(actual.diagnostics, expected.diagnostics, "{source:?}");
    assert_eq!(
        actual.diagnostic_owners, expected.diagnostic_owners,
        "{source:?}"
    );
}

fn edit(start: usize, end: usize, replacement: &str) -> TextEdit<'_> {
    TextEdit {
        span: TextSpan::bounds(start as u32, end as u32),
        replacement,
    }
}

#[test]
fn wraps_reuse_tokens_and_recompute_trivia_ownership() {
    let options = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    for source in [
        "EVALUATE Sales \r\nORDER BY 'Sales'[Total]",
        "EVALUATE ROW(\"x\", [Total], \"y\", 2, \"discount\", SUM('Sales'[Discount]), \"z\", 4) \r\nORDER BY [Total]",
    ] {
        let end = source.find(" \r").unwrap();
        let edits = [
            edit(9, 9, "CALCULATETABLE(\n "),
            edit(end, end, ") // note"),
        ];
        let text = crate::apply_edits(source, &edits).unwrap();
        let mut tree = parse(source, options);
        assert!(can_reuse(source, &edits, &text, &tree));
        assert!(relex(&edits, &text, &mut tree));
        let expected = crate::lex(&text, Default::default());
        assert_eq!(tree.tokens, expected.tokens);
        assert_eq!(tree.trivia, expected.trivia);
    }
}

#[test]
fn rename_reuses_structure_only_for_a_single_complete_token_and_matching_options() {
    let source = "SUM('T'[a]) + [b]";
    let options = ParseOptions::default();
    let mut tree = parse(source, options);
    let rename = edit(7, 10, "[a]]😀]");
    let mut out = crate::apply_edits(source, &[rename]).unwrap();
    assert!(crate::lexer::rename_bracketed(&out, rename, &mut tree));
    assert_identical(&tree, &parse(&out, options), &out);
    for (replacement, max_depth) in [("[a] + [b]", 256), ("[x]]", 256), ("[z]", 0)] {
        parse_into(source, options, &mut tree);
        let changed = ParseOptions {
            max_depth,
            ..options
        };
        apply_edits_and_parse_into(
            source,
            &[edit(7, 10, replacement)],
            changed,
            &mut tree,
            &mut out,
        )
        .unwrap();
        assert_identical(&tree, &parse(&out, changed), &out);
    }
}

#[test]
fn unrepresentable_revision_is_rejected_before_splicing() {
    let options = ParseOptions::default();
    let mut tree = parse("1", options);
    let mut out = String::from("unchanged");
    let replacement = "x".repeat(1 << 20);
    let edits = vec![edit(0, 0, &replacement); 4096];
    assert_eq!(
        apply_edits_and_parse_into("1", &edits, options, &mut tree, &mut out),
        Err(crate::EditError::OutputTooLarge)
    );
    assert_eq!(out, "unchanged");
    assert_identical(&tree, &parse("1", options), "1");
}

#[test]
fn fallback_and_rejected_edits_preserve_revision_contract() {
    let source = "SUM([😀]) /* a\nb */ + 2";
    let options = ParseOptions::default();
    let mut tree = parse(source, options);
    let mut out = String::from("untouched");
    assert_eq!(
        apply_edits_and_parse_into(source, &[edit(6, 6, "x")], options, &mut tree, &mut out),
        Err(crate::EditError::NotCharBoundary)
    );
    assert_eq!(out, "untouched");
    assert_identical(&tree, &parse(source, options), source);
    let at = source.find("a\n").unwrap();
    let edits = [edit(at, at, "*/")];
    let text = crate::apply_edits(source, &edits).unwrap();
    assert!(!relex(&edits, &text, &mut tree));
    apply_edits_and_parse_into(source, &edits, options, &mut tree, &mut out).unwrap();
    assert_identical(&tree, &parse(&text, options), &text);
    assert!(!can_reuse(&text, &edits, source, &tree));
    let long = " ".repeat(crate::MAX_CANDIDATE_LENGTH as usize) + "1";
    parse_into(&long, options, &mut tree);
    apply_edits_and_parse_into(&long, &[edit(0, 0, " ")], options, &mut tree, &mut out).unwrap();
    assert_identical(&tree, &parse(&out, options), &out);
    assert!(
        tree.diagnostics
            .iter()
            .any(|d| d.code == D::CandidateLengthExceeded)
    );
}

#[test]
fn adversarial_edits_match_fresh_parse() {
    const CASES: &[(SourceKind, &str)] = &[
        (
            SourceKind::Query,
            "DEFINE MEASURE 'T'[M] = SUM('T'[A])\nVAR x = 1.2e-3\nEVALUATE ROW(\"x\", [M]+x) ORDER BY [M]",
        ),
        (
            SourceKind::Query,
            "\u{feff}/// doc\r\nEVALUATE {dt\"2000-01-01\", \"😃\", [a]]b]} // end\n",
        ),
        (
            SourceKind::Expression,
            " VAR x = 12.34E+5 -- end\r\n RETURN F(x,, '日''本'[a], [b]) ",
        ),
        (
            SourceKind::Expression,
            "[x] + /* a\n/*b*/ c */ [y] + \"a\"\"b\" + 123 / 4",
        ),
        (
            SourceKind::Expression,
            "1 + 2 - 3 + 4 * 5 ^ 6 / 7 & 8 >= .2 && (3 <> 4)",
        ),
        (
            SourceKind::Expression,
            "F([a],\u{2028}  [b], \u{85} [c],\u{a0}[d])\n  // eof",
        ),
        (SourceKind::UdfBody, "(x: SCALAR VAL) => IF(x, [a], [b])"),
        (SourceKind::Expression, "# [bad\n + (1 +"),
        (SourceKind::Expression, ""),
    ];
    const MUTATIONS: &[&str] = &[
        "", "", "", "/*", "*/", "//", "--", "\"", "'", "[", "]", "]]", "\n", "\r", "\r\n", "dt\"",
        "dT", "X", "foo9", "8", "e+", ".2", "😀", "é", "名", "\u{feff}", "\u{2029}", "/*\n*/",
        "///a\n ", " ", "+", "-", "/", "*", "=", ">", "(", ")", ",", "[é😀]", "[x]]y]",
    ];
    let mut state = 0xdab1_e5ed_u32;
    let mut pick = |n: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % n
    };
    let mut actual = ParseArena::default();
    let mut expected = ParseArena::default();
    let mut out = String::new();
    let mut text = String::new();
    for i in 0..10_000 {
        let (source_kind, seed) = CASES[pick(CASES.len())];
        let options = ParseOptions {
            source_kind,
            ..Default::default()
        };
        text.clear();
        text.push_str(seed);
        parse_into(&text, options, &mut actual);
        // Exercise the next edit on the actual previous revision, including
        // recovery after an earlier mutation and reuse after a clean rename.
        for step in 0..2 {
            let mut edits = vec![];
            if step == 0
                && i % 5 == 0
                && let Some(t) = actual
                    .tokens
                    .iter()
                    .find(|t| t.kind == K::BracketedIdentifierToken)
            {
                let names = ["[x]", "[Long]]name]", "[😀]", "[]", "[bad]]", "[x]+[y]"];
                edits.push(TextEdit {
                    span: t.span,
                    replacement: names[pick(names.len())],
                });
            } else {
                let mut boundaries: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
                boundaries.push(text.len());
                let mut cursor = 0;
                for j in 0..(if i % 2 == 0 { 1 } else { 2 + pick(3) }) {
                    let start = match (i % 11, j) {
                        (0, 0) => boundaries.len() - 1,
                        (1, 0) => 0,
                        (2, 1) => cursor,
                        _ => cursor + pick(boundaries.len() - cursor),
                    };
                    cursor = start + pick(4.min(boundaries.len() - start));
                    edits.push(edit(
                        boundaries[start],
                        boundaries[cursor],
                        MUTATIONS[pick(MUTATIONS.len())],
                    ));
                }
                if i % 7 == 0 {
                    edits.reverse();
                }
            }
            let root =
                apply_edits_and_parse_into(&text, &edits, options, &mut actual, &mut out).unwrap();
            assert_eq!(root, parse_into(&out, options, &mut expected));
            assert_identical(&actual, &expected, &out);
            mem::swap(&mut out, &mut text);
        }
    }
}
