use dax_core::{DiagCode, LexOptions, TokenId, TokenKind as K, TokenState, TriviaKind as T, lex};
use std::borrow::Cow;

#[test]
fn element_cap_counts_trivia_before_considering_the_next_candidate() {
    let options = LexOptions {
        max_elements: 3,
        max_candidate_len: 2,
    };
    let source = "a\n /* open";
    let arena = lex(source, options);
    assert_eq!(arena.diagnostics.len(), 1);
    assert_eq!(arena.diagnostics[0].code, DiagCode::ElementCountExceeded);
    assert_eq!(arena.diagnostics[0].span.text(source), "/* open");
    assert_eq!(arena.tokens[1].state, TokenState::TerminalRecovery);
    assert_eq!(
        arena.trivia(TokenId::new(1).unwrap()).0[0]
            .span
            .text(source),
        " "
    );
    assert!(lex("a\n ", options).diagnostics.is_empty());
    let none = LexOptions {
        max_elements: 0,
        max_candidate_len: 0,
    };
    assert!(lex("", none).diagnostics.is_empty());
    assert_eq!(
        lex("a", none).diagnostics[0].code,
        DiagCode::ElementCountExceeded
    );
}

#[test]
fn candidate_cap_counts_utf16_and_fails_closed_at_the_first_excess_unit() {
    let mut source = format!("\"{}\u{1f600}\"", "x".repeat(1_048_572));
    let exact = lex(&source, LexOptions::default());
    assert!(exact.diagnostics.is_empty());
    assert_eq!(exact.tokens[0].span.length, 1_048_578);
    source.insert(1, 'x');
    source.push_str(" + 2");
    let over = lex(&source, LexOptions::default());
    assert_eq!(over.tokens.len(), 2);
    assert_eq!(over.tokens[0].state, TokenState::TerminalRecovery);
    assert_eq!(over.tokens[0].kind, K::BadToken);
    assert_eq!(over.tokens[0].value_text(&source), source);
    assert_eq!(over.diagnostics[0].code, DiagCode::CandidateLengthExceeded);
    assert_eq!(over.diagnostics[0].span, over.tokens[0].span);
    assert_eq!(over.tokens[1].span.start as usize, source.len());
}

#[test]
fn candidate_budget_resets_and_includes_prefixes_escapes_and_line_endings() {
    for candidate in [
        " \t\u{180e}\u{a0}\x0b",
        "\r\n",
        "vAr_1",
        "12345678.5",
        ".15E-2",
        "dt\"a\"\"\u{1f600}\"",
        "'a''b'",
        "[a]]b]",
        "[12345678]",
        "[12345678]]b]",
        "///\u{1f600}",
        "--x",
        "/*a/*b*/\u{2028}*/",
    ] {
        let source = format!("x+{candidate}\n0");
        let scan = |max_candidate_len| {
            lex(
                &source,
                LexOptions {
                    max_candidate_len,
                    ..Default::default()
                },
            )
        };
        let limit = candidate.encode_utf16().count() as i32;
        assert!(scan(limit).diagnostics.is_empty(), "{candidate:?}");
        let over = scan(limit - 1);
        assert_eq!(over.diagnostics.len(), 1, "{candidate:?}");
        assert_eq!(over.diagnostics[0].code, DiagCode::CandidateLengthExceeded);
        assert_eq!(over.diagnostics[0].span.text(&source), &source[2..]);
        assert_eq!(over.tokens[2].state, TokenState::TerminalRecovery);
    }
    for max_candidate_len in [i32::MIN, -1, 0] {
        let arena = lex(
            "x",
            LexOptions {
                max_candidate_len,
                ..Default::default()
            },
        );
        assert_eq!(arena.diagnostics[0].code, DiagCode::CandidateLengthExceeded);
    }
}

#[test]
fn word_scans_respect_utf16_limits_and_adjacent_tokens() {
    for n in (7..=16).chain(22..=25) {
        let run = "x".repeat(n);
        for candidate in [
            format!("_{run}Az09_"),
            format!("{}.12345678e-123456789", "9".repeat(n)),
            format!("{}\u{2000} \t", " \t".repeat(n)),
            format!("--{run}\u{1f600}"),
            format!("//{run}\u{1f600}"),
            format!("/*{run}/*\n*/{run}*/"),
            format!("dt\"{run}\"\"\u{1f600}\""),
            format!("\"{run}\r\n{run}\""),
            format!("[{run}]"),
            format!("'{run}'"),
            format!("'{run}''\u{1f600}'"),
            format!("[{run}]]\u{1f600}]"),
        ] {
            let source = format!("+{candidate}\u{2028}2");
            let units = candidate.encode_utf16().count() as i32;
            let scan = |max_candidate_len| {
                lex(
                    &source,
                    LexOptions {
                        max_candidate_len,
                        ..Default::default()
                    },
                )
            };
            let exact = scan(units);
            assert!(exact.diagnostics.is_empty(), "{source:?}");
            let span = exact
                .trivia
                .first()
                .filter(|t| t.span.start == 1)
                .map_or(exact.tokens[1].span, |t| t.span);
            assert_eq!(span.text(&source), candidate);
            let over = scan(units - 1);
            assert_eq!(over.diagnostics[0].code, DiagCode::CandidateLengthExceeded);
            assert_eq!(over.tokens[1].state, TokenState::TerminalRecovery);
            assert_eq!(over.tokens[1].span.text(&source), &source[1..]);
        }
    }
}

#[test]
fn identifier_stops_at_the_first_non_identifier_byte_in_each_lane() {
    for n in 0..24 {
        let prefix = format!("_{}", &"AZaz09__".repeat(3)[..n]);
        for c in (0..=127).map(char::from).chain(['\u{c1}', '\u{1f600}']) {
            let source = format!("{prefix}{c}zZ90_azA+0");
            let arena = lex(&source, Default::default());
            let expected = if c.is_ascii_alphanumeric() || c == '_' {
                source.len() - 2
            } else {
                prefix.len()
            };
            assert_eq!(arena.tokens[0].span.end() as usize, expected, "{source:?}");
        }
    }
}

#[test]
fn later_words_respect_closers_escapes_and_multiline_rules() {
    for n in 8..32 {
        let prefix = "x".repeat(n);
        for (open, close) in [("[", ']'), ("'", '\''), ("\"", '"'), ("Dt\"", '"')] {
            for body in ["".to_owned(), format!("{close}{close}a\u{1f600}")] {
                let token = format!("{open}{prefix}{body}{close}");
                let source = format!("{token}+12345678");
                let arena = lex(&source, Default::default());
                assert!(arena.diagnostics.is_empty(), "{source:?}");
                assert_eq!(arena.tokens[0].span.text(&source), token);
            }
            for newline in ["\r", "\n", "\r\n", "\u{2028}"] {
                let source = format!("{open}{prefix}{newline}abc{close}");
                let arena = lex(&source, Default::default());
                if close == '"' {
                    assert!(arena.diagnostics.is_empty(), "{source:?}");
                    assert_eq!(arena.tokens[0].span.text(&source), source);
                } else {
                    assert_eq!(arena.tokens[0].state, TokenState::Unterminated);
                    assert_eq!(arena.tokens[0].span.end() as usize, open.len() + n);
                }
            }
        }
    }
}

#[test]
fn packed_keywords_match_whole_identifiers_across_word_lengths() {
    let source = "iN VaR AxIs sHaPe ReTuRn mEaSuRe EvAlUaTe iN1 _VAR var_ aXis0 EVALUATEd fUnCtIoN";
    let arena = lex(source, LexOptions::default());
    assert_eq!(
        arena.tokens.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [
            K::InKeyword,
            K::VarKeyword,
            K::AxisKeyword,
            K::ShapeKeyword,
            K::ReturnKeyword,
            K::MeasureKeyword,
            K::EvaluateKeyword,
            K::IdentifierToken,
            K::IdentifierToken,
            K::IdentifierToken,
            K::IdentifierToken,
            K::IdentifierToken,
            K::FunctionKeyword,
            K::EndOfFileToken,
        ]
    );
}

#[test]
fn keyword_collisions_remain_identifiers_and_total_stays_contextual() {
    let source = "If MIN MAX eVal var_ not_ TOTALS TRUE";
    let arena = lex(source, LexOptions::default());
    for token in &arena.tokens[..arena.tokens.len() - 1] {
        assert_eq!(token.kind, K::IdentifierToken);
        assert!(dax_core::is_valid_bare_identifier(token.span.text(source)));
    }
    assert!(dax_core::is_valid_bare_identifier("ToTaL"));
    assert_eq!(
        lex("ToTaL", LexOptions::default()).tokens[0].kind,
        K::TotalKeyword
    );
}

#[test]
fn fixed_punctuation_preserves_operator_lookahead_at_the_candidate_limit() {
    for op in ["==", "=>", "&&", "||", "<>", "<=", ">="] {
        let source = format!("(){{}},@:+*^{op}=");
        let exact = lex(
            &source,
            LexOptions {
                max_candidate_len: 2,
                ..Default::default()
            },
        );
        assert!(exact.diagnostics.is_empty());
        for token in &exact.tokens {
            assert_eq!(token.kind.fixed_text(), Some(token.span.text(&source)));
        }
        assert_eq!(exact.tokens[10].span.text(&source), op);
        let over = lex(
            &source,
            LexOptions {
                max_candidate_len: 1,
                ..Default::default()
            },
        );
        assert_eq!(over.diagnostics[0].code, DiagCode::CandidateLengthExceeded);
        assert_eq!(over.diagnostics[0].span.text(&source), &source[10..]);
    }
}

#[test]
fn doubled_delimiters_decode_across_words_and_multibyte_characters() {
    for n in (0..16).chain([31, 32, 65]) {
        let prefix = "x".repeat(n);
        let source =
            format!("[{prefix}]]]]\u{1f600}abcdefgh]]z] '{prefix}\u{1f600}\u{4eba}abcdefgh'");
        let arena = lex(&source, Default::default());
        assert_eq!(
            arena.tokens[0].value_text(&source),
            format!("{prefix}]]\u{1f600}abcdefgh]z")
        );
        assert!(
            matches!(arena.tokens[1].value_text(&source), Cow::Borrowed(s)
            if s == format!("{prefix}\u{1f600}\u{4eba}abcdefgh"))
        );
    }
}

#[test]
fn value_text_borrows_until_a_doubled_delimiter_needs_decoding() {
    let source = "SuM dt\"2026\" 'a''b'[c]]d] \"unterminated\"\"";
    let arena = lex(source, LexOptions::default());
    let value = |i: usize| arena.tokens[i].value_text(source);
    assert!(matches!(value(0), Cow::Borrowed("SuM")));
    assert!(matches!(value(1), Cow::Borrowed("2026")));
    assert!(matches!(value(2), Cow::Owned(s) if s == "a'b"));
    assert_eq!(value(3), "c]d");
    assert_eq!(value(4), "unterminated\"");
    assert!(matches!(value(5), Cow::Borrowed("")));
}

#[test]
fn maximal_lexemes_and_incomplete_delimiters_respect_boundaries() {
    let source = "dT\"a\nb\" == .5E-2 && 1..2 <> 1e+ => 'x\u{85}[y\r\n\"open";
    let arena = lex(source, LexOptions::default());
    assert_eq!(
        arena.tokens.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [
            K::DateLiteralToken,
            K::StrictEqualsToken,
            K::ScientificLiteralToken,
            K::AndAndToken,
            K::IntegerLiteralToken,
            K::DotToken,
            K::DecimalLiteralToken,
            K::NotEqualsToken,
            K::IntegerLiteralToken,
            K::IdentifierToken,
            K::PlusToken,
            K::LambdaArrowToken,
            K::QuotedIdentifierToken,
            K::BracketedIdentifierToken,
            K::StringLiteralToken,
            K::EndOfFileToken,
        ]
    );
    assert_eq!(
        arena.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
        [
            DiagCode::UnterminatedQuotedIdentifier,
            DiagCode::UnterminatedBracketedIdentifier,
            DiagCode::UnterminatedString,
        ]
    );
    assert_eq!(
        arena.diagnostics[1].span.start as usize,
        source.find('[').unwrap()
    );
    assert_eq!(arena.diagnostics[1].span.length, 2);
}

#[test]
fn nested_multiline_trivia_splits_once_and_eof_does_not_steal_the_tail() {
    let source = "\u{feff}/// doc\r\nvAr /* outer /*\u{2028}*/ x */\t--next\nx\u{180e}/* open";
    let arena = lex(source, LexOptions::default());
    let trivia = |index| {
        let (leading, trailing) = arena.trivia(TokenId::new(index).unwrap());
        (
            leading.iter().map(|t| t.kind).collect::<Vec<_>>(),
            trailing.iter().map(|t| t.kind).collect::<Vec<_>>(),
        )
    };
    assert_eq!(arena.tokens[0].kind, K::VarKeyword);
    assert_eq!(
        trivia(0),
        (
            vec![
                T::ByteOrderMarkTrivia,
                T::DocumentationCommentTrivia,
                T::EndOfLineTrivia
            ],
            vec![T::WhitespaceTrivia, T::DelimitedCommentTrivia]
        )
    );
    assert_eq!(
        trivia(1),
        (
            vec![
                T::WhitespaceTrivia,
                T::DashDashCommentTrivia,
                T::EndOfLineTrivia
            ],
            vec![T::WhitespaceTrivia, T::DelimitedCommentTrivia]
        )
    );
    assert_eq!(
        arena.diagnostics[0].code,
        DiagCode::UnterminatedDelimitedComment
    );
    assert!(arena.tokens[1].contains_diagnostics && !arena.tokens[1].owns_diagnostics);
    assert_eq!(arena.tokens[2].kind, K::EndOfFileToken);
    assert_eq!(arena.tokens[2].state, TokenState::Terminated);
    assert_eq!(trivia(2), (vec![], vec![]));
}
