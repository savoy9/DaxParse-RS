use dax_core::{
    LexOptions, ParseArena, ParseOptions, SourceKind, lex_into, parse_into, validate_into,
};
use std::hint::black_box;

#[path = "../../allocation_counter.rs"]
mod counter;

#[test]
fn reductions_reuse_names_and_deep_scopes() {
    let mut source = "DEFINE ".to_string();
    for i in 0..70 {
        source.push_str(&format!("VAR v{i} = 'O''Brien'[a]]b] "));
    }
    source.push_str("EVALUATE Demo . F(v69, @x, #, v0) /* open");
    let options = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    let expected = dax_core::parse(&source, options);
    let mut scratch = dax_core::ReducedReferences::default();
    let mut diagnostics = ParseArena::default();
    let mut run = || {
        for reference in scratch.extract(&source, options, &mut diagnostics) {
            black_box(reference);
        }
        assert_eq!(diagnostics.diagnostics, expected.diagnostics);
        assert!(!diagnostics.diagnostics.is_empty());
        assert_eq!(diagnostics.nodes.capacity(), 0);
    };
    run();
    let before = counter::snapshot().calls;
    run();
    assert_eq!(counter::snapshot().calls, before);
}

#[test]
fn navigation_and_buffered_roundtrip_do_not_allocate_for_wide_inputs() {
    for tail in ["1", "# 1"] {
        let source = format!("F({}{tail})", "1, ".repeat(128));
        let tree = dax_core::parse(&source, Default::default());
        let root = tree.root().unwrap();
        let mut text = String::with_capacity(source.len());
        let before = counter::snapshot().calls;
        for structured in [false, true] {
            black_box(tree.descendant_nodes(root, structured).count());
            black_box(tree.descendant_nodes_and_tokens(root, structured).count());
            black_box(tree.descendant_tokens(root, structured).count());
            black_box(tree.descendant_trivia(root, structured).count());
        }
        tree.write_full_text(root, &source, &mut text);
        assert_eq!(counter::snapshot().calls, before);
        assert_eq!(text, source);
        assert_eq!(tree.to_full_string(root, &source), source);
        assert_eq!(counter::snapshot().calls, before + 1);
    }
}

#[test]
fn direct_views_borrow_the_arena() {
    let tree = dax_core::parse("VAR x = 1 RETURN F(x,,3)", Default::default());
    let vars = tree
        .descendant_nodes(tree.root().unwrap(), false)
        .next()
        .unwrap();
    let before = counter::snapshot().calls;
    let decl = tree.declarations(vars).next().unwrap();
    assert!(tree.declaration(decl).unwrap().initializer.is_some());
    let call = tree.return_expression(vars).unwrap();
    assert!(tree.callee(call).is_some());
    assert!(tree.delimiters(call).is_some());
    assert_eq!(tree.argument_slots(call).count(), 3);
    assert_eq!(tree.arguments(call).count(), 2);
    assert_eq!(counter::snapshot().calls, before);
}

#[test]
fn shallow_references_keep_scope_and_wide_lists_inline() {
    let mut source = String::new();
    for i in 0..16 {
        source.push_str(&format!("VAR v{i} = 1 "));
    }
    source.push_str(&format!("RETURN F({}v15)", "V0,".repeat(100)));
    let tree = dax_core::parse(&source, Default::default());
    assert!(tree.diagnostics.is_empty());
    let mut out = Vec::with_capacity(102);
    let before = counter::snapshot().calls;
    tree.references_into(tree.root().unwrap(), &source, &mut out);
    assert_eq!(out.len(), 102);
    assert_eq!(tree.references(&source).count(), 102);
    assert_eq!(counter::snapshot().calls, before);
}

#[test]
fn sorted_edits_and_ascii_offsets_reuse_storage() {
    use dax_core::{
        BoundaryOwnership, TextEdit, TextSpan, Utf16Mapper, apply_edits_in_span_into,
        apply_edits_into,
    };
    let mut output = String::with_capacity(32);
    let edits = [
        TextEdit {
            span: TextSpan {
                start: 0,
                length: 0,
            },
            replacement: "SUM(",
        },
        TextEdit {
            span: TextSpan {
                start: 3,
                length: 0,
            },
            replacement: ")",
        },
    ];
    let before = counter::snapshot().calls;
    for _ in 0..100 {
        apply_edits_into(black_box("[X]"), black_box(&edits), &mut output).unwrap();
        apply_edits_in_span_into(
            black_box("[X] + 1"),
            TextSpan {
                start: 0,
                length: 3,
            },
            black_box(&edits),
            BoundaryOwnership::Both,
            &mut output,
        )
        .unwrap();
        let mapper = Utf16Mapper::new(black_box(&output));
        assert_eq!(mapper.byte_to_utf16(8), Some(8));
        assert_eq!(mapper.utf16_to_byte(8), Some(8));
    }
    assert_eq!(counter::snapshot().calls, before);
    assert_eq!(output, "SUM([X])");
}

#[test]
fn warmed_syntax_substitutions_reuse_fragment_storage() {
    use dax_core::{TextEdit, TextSpan, apply_edits_and_parse_into};
    let source = "F(1, [x], [last]) + SUM('T'[A])";
    let mut tree = ParseArena::default();
    let mut out = String::new();
    let edit = |start, length, replacement| TextEdit {
        span: TextSpan { start, length },
        replacement,
    };
    let mut run = || {
        for edits in [
            &[edit(2, 1, "123.45")][..],
            &[edit(5, 3, "IF([a], 2, 3)")],
            &[edit(5, 0, "ABS("), edit(8, 0, ")")],
        ] {
            parse_into(source, ParseOptions::default(), &mut tree);
            apply_edits_and_parse_into(source, edits, ParseOptions::default(), &mut tree, &mut out)
                .unwrap();
            assert!(tree.diagnostics.is_empty());
        }
    };
    run();
    let before = counter::snapshot().calls;
    for _ in 0..100 {
        run();
    }
    assert_eq!(counter::snapshot().calls, before);
}

#[test]
fn warmed_incremental_fallback_reuses_diagnostic_storage() {
    use dax_core::{TextEdit, TextSpan, apply_edits_and_parse_into};
    let source = "SUM([Amount])";
    let edits = [TextEdit {
        span: TextSpan {
            start: 6,
            length: 6,
        },
        replacement: "x",
    }];
    let mut tree = ParseArena::default();
    let mut out = String::new();
    let mut run = || {
        parse_into(source, ParseOptions::default(), &mut tree);
        apply_edits_and_parse_into(source, &edits, ParseOptions::default(), &mut tree, &mut out)
            .unwrap();
        assert_eq!(out, "SUM([Ax)");
        assert!(!tree.diagnostics.is_empty());
    };
    run();
    let before = counter::snapshot().calls;
    for _ in 0..100 {
        run();
    }
    assert_eq!(counter::snapshot().calls, before);
}

#[test]
fn warmed_lexer_and_parser_reuse_storage_even_during_recovery() {
    let mut arena = ParseArena::default();
    let rows = [
        "/// doc\nDEFINE MEASURE 'O''Brien'[Net] = SUM([Amount]) /*\n*/ EVALUATE {1, 2}",
        "\u{1f600} # \u{feff} ? /* open",
        "dt\"2026\" <> 1.56e-10",
        "",
    ];
    for row in rows {
        lex_into(row, LexOptions::default(), &mut arena);
    }
    let before = counter::snapshot().calls;
    for _ in 0..100 {
        for row in rows {
            lex_into(black_box(row), LexOptions::default(), &mut arena);
            black_box(&arena);
        }
    }
    let after = counter::snapshot().calls;
    assert_eq!(after - before, 0);
    assert_eq!(arena.tokens.len(), 1);
    assert!(
        arena.trivia.is_empty()
            && arena.diagnostics.is_empty()
            && arena.diagnostic_owners.is_empty()
    );

    let cases = [
        (SourceKind::Query, rows[0]),
        (
            SourceKind::Query,
            "DEFINE FUNCTION F.2T = () => 1 EVALUATE t.Dist.2t()",
        ),
        (
            SourceKind::Query,
            "DEFINE TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP [X] VAR a=VAR.P(T[X]) EVALUATE F(T.INV.2T(a), ROWS COLUMNS, ASC BLANKS LAST)",
        ),
        (SourceKind::Expression, rows[1]),
        (
            SourceKind::UdfBody,
            "(x: scalar val scalar more, [y]) => VAR z = f(g(1)) RETURN z",
        ),
        (SourceKind::Expression, "1^2^3^4^5"),
        (SourceKind::FormulaDefinition, "Sales[Net] = SUM([Amount])"),
        (SourceKind::VisualCalculation, ""),
    ];
    let mut validation = ParseArena::default();
    let mut run = |arena: &mut ParseArena| {
        for (source_kind, source) in cases {
            let options = ParseOptions {
                source_kind,
                max_depth: 2,
                ..Default::default()
            };
            black_box(parse_into(black_box(source), options, arena));
            validate_into(black_box(source), options, &mut validation);
            assert_eq!(validation.diagnostics, arena.diagnostics);
        }
    };
    run(&mut arena);
    let before = counter::snapshot().calls;
    for _ in 0..100 {
        run(&mut arena);
    }
    let after = counter::snapshot().calls;
    assert_eq!(after - before, 0);
    assert_eq!(arena.diagnostics.len(), 1);
    assert!(arena.skipped.is_empty());

    let root = parse_into("# 1 + 2", ParseOptions::default(), &mut arena);
    let before = counter::snapshot().calls;
    let eof = arena.find_token(root, 7, false).unwrap();
    let after = counter::snapshot().calls;
    assert_eq!(
        arena.tokens[eof.index()].kind,
        dax_core::TokenKind::EndOfFileToken
    );
    assert_eq!(
        after - before,
        0,
        "looking up the root EOF should not allocate"
    );
}
