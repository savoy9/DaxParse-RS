use dax_core::{LexOptions, ParseArena, ParseOptions, SourceKind, lex_into, parse_into};
use std::hint::black_box;

#[path = "../../allocation_counter.rs"]
mod counter;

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
        (SourceKind::Expression, rows[1]),
        (
            SourceKind::UdfBody,
            "(x: scalar val scalar more, [y]) => VAR z = f(g(1)) RETURN z",
        ),
        (SourceKind::Expression, "1^2^3^4^5"),
        (SourceKind::FormulaDefinition, "Sales[Net] = SUM([Amount])"),
        (SourceKind::VisualCalculation, ""),
    ];
    let run = |arena: &mut ParseArena| {
        for (source_kind, source) in cases {
            let options = ParseOptions {
                source_kind,
                max_depth: 2,
                ..Default::default()
            };
            black_box(parse_into(black_box(source), options, arena));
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
