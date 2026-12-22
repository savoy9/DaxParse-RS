use dax_core::{
    DiagCode as D, NodeKind as N, ParseOptions, SourceKind, TokenKind as K, TokenState, parse,
};

#[test]
fn query_target_errors_preserve_the_declaration_and_next_statement() {
    let options = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    for (entity, target, rhs, code) in [
        ("MEASURE", "bad", "1", "DAXP1207"),
        ("MEASURE", "[bad]", "1", "DAXP1207"),
        ("MEASURE", "'bad'", "1", "DAXP1207"),
        ("COLUMN", "bad", "1", "DAXP1207"),
        ("COLUMN", "[bad]", "1", "DAXP1207"),
        ("COLUMN", "'bad'", "1", "DAXP1207"),
        ("TABLE", "[bad]", "{1}", "DAXP1208"),
        ("FUNCTION", "[bad]", "() => 1", "DAXP1209"),
        ("FUNCTION", "'bad'", "() => 1", "DAXP1209"),
    ] {
        let src = format!("DEFINE {entity} {target} = {rhs} EVALUATE {{1}}");
        let tree = parse(&src, options);
        let root = tree.root().unwrap();
        assert_eq!(tree.to_full_string(root, &src), src);
        let [issue] = tree.diagnostics.as_slice() else {
            panic!("{src}: {:?}", tree.diagnostics);
        };
        assert_eq!(issue.code.as_str(), code);
        assert_eq!(issue.span.text(&src), target);
        let section = tree.children(root)[0].node().unwrap();
        let decl = tree
            .declaration(tree.declarations(section).next().unwrap())
            .unwrap();
        assert_eq!(tree.trimmed_span(decl.name.node().unwrap()), issue.span);
        assert_eq!(tree.trimmed_span(decl.initializer.unwrap()).text(&src), rhs);
        let statement = tree.children(root)[1].node().unwrap();
        assert_eq!(tree.nodes[statement.index()].kind, N::EvaluateStatement);
        let mut validation = dax_core::ParseArena::default();
        dax_core::validate_into(&src, options, &mut validation);
        assert_eq!(validation.diagnostics, tree.diagnostics);
    }
}

#[test]
fn query_qualification_does_not_require_binding_or_apply_to_standalone_formulas() {
    for (source_kind, src) in [
        (
            SourceKind::Query,
            "DEFINE MEASURE T[bad] = 1 COLUMN 'T'[c] = 1 EVALUATE {[bad]}",
        ),
        (
            SourceKind::Query,
            "DEFINE MEASURE 'T' /* trivia */ [bad] = 1 COLUMN T[c] = 1 EVALUATE {1}",
        ),
        (
            SourceKind::Query,
            "DEFINE TABLE 'T' = {1} TABLE S = {2} VAR v = 1 FUNCTION F.X = () => 1 EVALUATE S",
        ),
        (SourceKind::FormulaDefinition, "MEASURE [bad] = 1"),
        (SourceKind::FormulaDefinition, "COLUMN bad = 1"),
        (SourceKind::FormulaDefinition, "TABLE [bad] = {1}"),
    ] {
        let tree = parse(
            src,
            ParseOptions {
                source_kind,
                ..Default::default()
            },
        );
        assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
    }
}

#[test]
fn var_operand_owns_the_entire_return_expression() {
    for prefix in ["3 +", "3 *", "3 &&", "3 =", "3 IN", "3 ^", "-", "+", "NOT"] {
        let src = format!("{prefix} VAR x = 4 RETURN x + 1");
        let tree = parse(&src, ParseOptions::default());
        assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
        let outer = tree.expression(tree.root().unwrap()).unwrap();
        let operand = tree.children(outer).last().unwrap().node().unwrap();
        assert_eq!(tree.nodes[operand.index()].kind, N::VariableExpression);
        let result = tree.return_expression(operand).unwrap();
        assert_eq!(tree.trimmed_span(result).text(&src), "x + 1");
    }
}

#[test]
fn malformed_variation_suffixes_still_report_errors() {
    for src in [
        "T[C]..[Date]",
        "T[C].",
        "T[C].Date",
        "[C].[Date]",
        "T[C].[Date].[Year]",
    ] {
        let tree = parse(src, ParseOptions::default());
        assert!(!tree.diagnostics.is_empty(), "{src}");
        assert_eq!(tree.to_full_string(tree.root().unwrap(), src), src);
    }
}

#[test]
fn expression_and_visual_ordering_have_separate_owners() {
    let src = "DEFINE FUNCTION F = (x: VAL, y = 2) => x + y FORMAT_STRING = \"0\" EVALUATE { F(1) } WITH VISUAL SHAPE AXIS 0 GROUP [a] TOTAL [b] ORDER BY [a] DESC BLANKS FIRST DENSIFY [d] ORDER BY [a] START AT 1";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    );
    assert!(tree.diagnostics.is_empty());
    let parents = tree
        .descendant_nodes(tree.root().unwrap(), false)
        .map(|n| tree.nodes[n.index()])
        .filter(|n| n.kind == N::OrderByClause)
        .map(|n| tree.nodes[n.parent.unwrap().index()].kind)
        .collect::<Vec<_>>();
    assert_eq!(parents, [N::VisualAxisClause, N::EvaluateStatement]);
}

#[test]
fn repeated_hint_reports_duplicate_before_inversion_on_identical_span() {
    let src = "(x: scalar val scalar)=> x";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            ..Default::default()
        },
    );
    assert_eq!(
        tree.diagnostics()
            .map(|d| (d.code, d.span.start, d.span.length))
            .collect::<Vec<_>>(),
        [
            (D::DuplicateParameterHint, 15, 6),
            (D::ParameterHintsOutOfOrder, 15, 6)
        ]
    );
}

#[test]
fn lexer_terminal_remainder_is_skipped_onto_physical_eof() {
    let source = format!("1 + {} + 2", "x".repeat(1_048_577));
    let tree = parse(&source, ParseOptions::default());
    let root = tree.root().unwrap();
    assert_eq!(tree.to_full_string(root, &source), source);
    assert_eq!(
        tree.diagnostics().map(|d| d.code).collect::<Vec<_>>(),
        [
            D::ExpressionExpected,
            D::UnexpectedContentAfterExpression,
            D::CandidateLengthExceeded
        ]
    );
    let eof = tree.find_token(root, 4, false).unwrap();
    let skipped = tree.find_token(root, 4, true).unwrap();
    assert_eq!(tree.tokens[eof.index()].kind, K::EndOfFileToken);
    assert_eq!(
        tree.tokens[skipped.index()].state,
        TokenState::TerminalRecovery
    );
}

#[test]
fn quoting_preserves_values_and_contextual_names() {
    use dax_core::{
        is_valid_bare_identifier, quote_bracketed_name, quote_string_literal, quote_table_name,
    };
    assert!(is_valid_bare_identifier("ToTaL"));
    assert!(!is_valid_bare_identifier("DEFINE"));
    assert!(!is_valid_bare_identifier("9abc"));
    let name = "O'Brien] \"Net\"";
    for text in [
        quote_table_name(name),
        quote_bracketed_name(name),
        quote_string_literal(name),
    ] {
        let tree = parse(&text, ParseOptions::default());
        assert!(tree.diagnostics.is_empty());
        assert_eq!(tree.tokens[0].value_text(&text), name);
    }
}

#[test]
fn doc_tags_use_dotnet_letter_and_decimal_digit_categories() {
    let src = "/// @param x - scale\n/// @x\u{b2} is shorthand\n/// @\u{2170} text\n/// @\u{345} mark\n/// @\u{3b1}\u{660} ok\n(x) => x^2";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            ..Default::default()
        },
    );
    let doc = tree.doc_comment(tree.root().unwrap(), src).unwrap();
    assert_eq!(
        doc.parameters[0].description,
        "scale\n@x\u{b2} is shorthand\n@\u{2170} text\n@\u{345} mark"
    );
    assert_eq!(doc.tags[1].name, "\u{3b1}\u{660}");
    assert_eq!(doc.tags.len(), 2);
}

#[test]
fn refused_lambda_does_not_duplicate_or_displace_eof_trivia() {
    let source = "  /* open";
    let tree = parse(
        source,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            max_depth: 0,
            ..Default::default()
        },
    );
    let root = tree.root().unwrap();
    assert_eq!(tree.to_full_string(root, source), source);
    assert_eq!(tree.nodes[root.index()].full_span.text(source), source);
    assert_eq!(
        tree.token_full_span(tree.find_token(root, 0, false).unwrap())
            .start,
        0
    );
    assert_eq!(
        tree.diagnostics()
            .filter(|d| d.code == D::UnterminatedDelimitedComment)
            .count(),
        1
    );
}

#[test]
fn udf_docs_attach_across_one_line_break_and_preserve_tag_order() {
    let src = "/// detached\n\n/// Double it\n/// @param {INT64} x - value\n/// @returns {INT64} - result\n/// @custom info\n(x: INT64) => x*2";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            ..Default::default()
        },
    );
    let doc = tree.doc_comment(tree.root().unwrap(), src).unwrap();
    assert_eq!(doc.summary, "Double it");
    assert_eq!(doc.parameters[0].name, "x");
    assert_eq!(doc.parameters[0].type_hint.as_deref(), Some("INT64"));
    assert_eq!(doc.parameters[0].description, "value");
    assert_eq!(doc.returns.as_deref(), Some("result"));
    assert_eq!(doc.tags[2].name, "custom");
    let xml = "/// <summary>Do it</summary>\n/// <param name='x'>arg</param>\nx";
    let tree = parse(xml, ParseOptions::default());
    let doc = tree.doc_comment(tree.root().unwrap(), xml).unwrap();
    assert_eq!(doc.summary, "Do it");
    assert_eq!(doc.parameters[0].description, "arg");
}

#[test]
fn navigation_can_enter_skipped_tokens_without_changing_ordinary_neighbors() {
    let src = "  1 + # 2  ";
    let tree = parse(src, ParseOptions::default());
    let root = tree.root().unwrap();
    let outer = tree.find_token(root, 6, false).unwrap();
    let inner = tree.find_token(root, 6, true).unwrap();
    assert_eq!(tree.tokens[outer.index()].span.text(src), "2");
    assert_eq!(tree.tokens[inner.index()].span.text(src), "#");
    let plus = tree.prev_token(outer, false).unwrap();
    assert_eq!(tree.next_token(plus, false), Some(outer));
    assert_eq!(tree.next_token(inner, true), None);
    let skipped = tree
        .find_node(root, tree.tokens[inner.index()].span, true, true)
        .unwrap();
    assert_eq!(tree.nodes[skipped.index()].kind, N::SkippedTokens);
    assert_eq!(tree.ancestors(skipped).count(), 0);
    assert_eq!(tree.trimmed_span(root).text(src), "1 + # 2");
    assert_eq!(tree.descendant_tokens(root, true).count(), 5);
    assert_eq!(tree.to_full_string(root, src), src);
}

#[test]
fn clean_roundtrip_reads_token_and_trivia_spans_individually() {
    let source = "1 + 2";
    let mut tree = parse(source, ParseOptions::default());
    let root = tree.root().unwrap();
    assert!(!tree.nodes[root.index()].contains_recovery);
    tree.tokens[0].span = tree.tokens[2].span;
    tree.trivia[0].span = tree.tokens[1].span;
    assert_eq!(tree.to_full_string(root, source), "2++ 2");
}

#[test]
fn deep_preorder_resumes_siblings_after_a_structured_run() {
    let source = format!(" {}# /*skip*/ 7{} ", "(".repeat(96), ")".repeat(96));
    let tree = parse(&source, ParseOptions::default());
    let root = tree.root().unwrap();
    assert!(tree.nodes[root.index()].contains_recovery);
    let [(wrapper, run)] = tree.skipped[..] else {
        panic!("expected one skipped run");
    };
    let mut expected = Vec::new();
    let mut node = tree.children(root)[0].node().unwrap();
    let mut closes = Vec::new();
    for _ in 0..96 {
        let [open, inner, close] = tree.children(node) else {
            panic!("expected a parenthesized expression");
        };
        expected.extend([node.into(), *open]);
        closes.push(*close);
        node = inner.node().unwrap();
    }
    expected.push(node.into());
    let owner = expected.len();
    expected.extend(tree.children(node));
    expected.extend(closes.into_iter().rev());
    expected.push(tree.children(root)[1]);
    assert!(
        tree.descendant_nodes_and_tokens(root, false)
            .eq(expected.iter().copied())
    );
    expected.splice(owner..owner, [run.into(), tree.children(run)[0]]);
    assert!(
        tree.descendant_nodes_and_tokens(root, true)
            .eq(expected.iter().copied())
    );
    assert!(
        tree.descendant_nodes(root, true)
            .eq(expected.iter().filter_map(|c| c.node()))
    );
    assert!(
        tree.descendant_tokens(root, true)
            .eq(expected.iter().filter_map(|c| c.token()))
    );
    let trivia = tree.descendant_trivia(root, true).collect::<Vec<_>>();
    assert!(std::ptr::eq(trivia[1], &tree.trivia[wrapper as usize]));
    assert_eq!(trivia[3].span.text(&source), "/*skip*/");
    assert_eq!(tree.to_full_string(run, &source), "# /*skip*/ ");
    assert_eq!(tree.to_full_string(root, &source), source);
    assert_eq!(tree.trimmed_span(root).text(&source), source.trim());
}

#[test]
fn subtree_text_and_token_lookup_respect_trivia_and_zero_width_edges() {
    for source in [
        "  F(,1,, /*a*/ 2) \n  + 'T'[x] \n  ",
        "VAR x = 1",
        "F(1 + # 2, 3",
        "/* only trivia */",
        "",
    ] {
        let tree = parse(source, ParseOptions::default());
        for (i, n) in tree.nodes.iter().enumerate() {
            let node = dax_core::NodeId::new(i as u32).unwrap();
            let full = n.full_span;
            let mut out = String::from("prefix:");
            tree.write_full_text(node, source, &mut out);
            assert_eq!(out.strip_prefix("prefix:").unwrap(), full.text(source));
            let tokens = tree.descendant_tokens(node, false).collect::<Vec<_>>();
            for pos in full.start..full.end() {
                let expected = tokens
                    .iter()
                    .copied()
                    .find(|&t| tree.token_full_span(t).end() > pos);
                assert_eq!(
                    tree.find_token(node, pos, false),
                    expected,
                    "{source} at {pos}"
                );
            }
            assert_eq!(
                tree.find_token(node, full.end(), true),
                tokens.last().copied()
            );
            let mut visible = tokens
                .iter()
                .filter(|&&t| tree.token_full_span(t).length != 0);
            if let Some(&first) = visible.next() {
                let last = visible.next_back().copied().unwrap_or(first);
                assert_eq!(
                    tree.trimmed_span(node).start,
                    tree.tokens[first.index()].span.start
                );
                assert_eq!(
                    tree.trimmed_span(node).end(),
                    tree.tokens[last.index()].span.end()
                );
            } else {
                assert_eq!(tree.trimmed_span(node), full);
            }
        }
    }
}

#[test]
fn skipped_run_preserves_both_trivia_sides_and_trailing_diagnostic() {
    let src = "1 + #\n  2 /* open";
    let mut tree = parse(src, ParseOptions::default());
    let root = tree.root().unwrap();
    let two = tree.find_token(root, 8, false).unwrap();
    let (leading, trailing) = tree.trivia(two);
    assert_eq!(leading[0].span.text(src), "#\n");
    assert_eq!(leading[1].span.text(src), "  ");
    assert_eq!(trailing.last().unwrap().span.text(src), "/* open");
    assert_eq!(tree.token_full_span(two).text(src), "#\n  2 /* open");
    assert!(tree.nodes[root.index()].contains_recovery);
    assert_eq!(
        tree.diagnostic_owners.last(),
        Some(&dax_core::DiagnosticOwner::Trivia(
            tree.trivia.len() as u32 - 1
        ))
    );
    let clean = "1 + 2";
    let root = dax_core::parse_into(clean, ParseOptions::default(), &mut tree);
    assert!(tree.diagnostics.is_empty());
    assert!(!tree.nodes[root.index()].contains_recovery);
    assert_eq!(tree.to_full_string(root, clean), clean);
}

#[test]
fn refused_call_keeps_coincident_missing_tokens_and_skipped_structure() {
    let tree = parse(
        "f(g(1))",
        ParseOptions {
            max_depth: 1,
            ..Default::default()
        },
    );
    let missing: Vec<_> = tree
        .tokens
        .iter()
        .filter(|t| t.state == TokenState::Missing)
        .map(|t| (t.kind, t.span.start, t.owns_diagnostics))
        .collect();
    assert_eq!(
        missing,
        [(K::OpenParenToken, 3, true), (K::CloseParenToken, 3, false)]
    );
    assert_eq!(tree.skipped.len(), 2);
    assert_eq!(tree.nodes[tree.skipped[0].1.index()].kind, N::SkippedTokens);
    assert_eq!(
        tree.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
        [
            D::MaximumNestingDepthExceeded,
            D::UnexpectedContentAfterExpression
        ]
    );
    assert_eq!(
        tree.nodes.last().unwrap().kind,
        SourceKind::Expression.root()
    );
}
