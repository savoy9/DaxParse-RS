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
