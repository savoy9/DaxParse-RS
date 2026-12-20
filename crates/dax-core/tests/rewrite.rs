use dax_core::{
    BoundaryOwnership::*, EditError, TextEdit, TextSpan, apply_edits, apply_edits_in_span,
    apply_edits_in_span_into, apply_edits_into,
};
use dax_core::{NodeKind, Patch, PatchMap, SpanMode::*, parse};

fn edit(start: u32, length: u32, replacement: &str) -> TextEdit<'_> {
    TextEdit {
        span: TextSpan { start, length },
        replacement,
    }
}

#[test]
fn table_subspan_owns_only_chosen_insertions_not_adjacent_replacements() {
    let source = "F(Sales,1)";
    let table = TextSpan {
        start: 2,
        length: 5,
    };
    let edits = [
        edit(7, 2, ",2"),
        edit(2, 5, "Net"),
        edit(2, 0, "G"),
        edit(7, 0, ")"),
        edit(2, 0, "("),
        edit(0, 2, "H("),
    ];
    assert_eq!(apply_edits(source, &edits).unwrap(), "H(G(Net),2)");
    for (ownership, expected) in [
        (Neither, "Net"),
        (Start, "G(Net"),
        (End, "Net)"),
        (Both, "G(Net)"),
    ] {
        assert_eq!(
            apply_edits_in_span(source, table, &edits, ownership).unwrap(),
            expected
        );
    }
    let empty = TextSpan {
        start: table.end(),
        length: 0,
    };
    for ownership in [Start, End, Both] {
        assert_eq!(
            apply_edits_in_span(source, empty, &edits, ownership).unwrap(),
            ")"
        );
    }
    assert_eq!(
        apply_edits_in_span(source, empty, &edits, Neither).unwrap(),
        ""
    );
}

#[test]
fn subspan_rejects_crossings_conflicts_and_invalid_utf8_without_writing() {
    let source = "a😀bcde";
    let span = TextSpan {
        start: 1,
        length: 6,
    };
    let mut out = String::from("previous");
    for (range, edits, error) in [
        (span, vec![edit(0, 5, "")], EditError::Overlap),
        (span, vec![edit(6, 2, "")], EditError::Overlap),
        (span, vec![edit(0, 8, "")], EditError::Overlap),
        (
            span,
            vec![edit(1, 5, ""), edit(5, 0, "")],
            EditError::Overlap,
        ),
        (span, vec![edit(1, 2, "")], EditError::NotCharBoundary),
        (span, vec![edit(u32::MAX, 1, "")], EditError::OutOfBounds),
        (edit(2, 5, "").span, vec![], EditError::NotCharBoundary),
        (edit(0, 3, "").span, vec![], EditError::NotCharBoundary),
        (edit(1, u32::MAX, "").span, vec![], EditError::OutOfBounds),
    ] {
        assert_eq!(
            apply_edits_in_span_into(source, range, &edits, Both, &mut out),
            Err(error)
        );
        assert_eq!(out, "previous");
    }
    let edits = [edit(5, 1, "x"), edit(7, 2, ""), edit(8, 1, "")];
    assert_eq!(
        apply_edits_in_span(source, span, &edits, Both).unwrap(),
        "😀xc"
    );
}

#[test]
fn two_edits_order_by_offset_then_insertion_and_keep_ties_stable() {
    for (edits, expected) in [
        ([edit(5, 0, ")"), edit(1, 0, "(")], "a(😀)"),
        ([edit(1, 4, "X"), edit(1, 0, "Y")], "aYX"),
        ([edit(1, 0, "X"), edit(1, 0, "Y")], "aXY😀"),
    ] {
        assert_eq!(apply_edits("a😀", &edits).unwrap(), expected);
    }
}

#[test]
fn insertions_keep_input_order_before_replacements_at_the_same_offset() {
    let edits = [
        edit(5, 0, "!"),
        edit(1, 4, "x"),
        edit(1, 0, "a"),
        edit(1, 0, "b"),
    ];
    assert_eq!(apply_edits("1😀2", &edits).unwrap(), "1abx!2");
    let mut output = String::from("unchanged");
    for (edits, error) in [
        ([edit(1, 4, ""), edit(0, 5, "")], EditError::Overlap),
        ([edit(0, 5, ""), edit(1, 0, "")], EditError::Overlap),
        ([edit(0, 0, ""), edit(1, 2, "")], EditError::NotCharBoundary),
        ([edit(0, 0, ""), edit(3, 0, "")], EditError::NotCharBoundary),
        (
            [edit(0, 0, ""), edit(u32::MAX, 2, "")],
            EditError::OutOfBounds,
        ),
        ([edit(0, 0, ""), edit(7, 0, "")], EditError::OutOfBounds),
    ] {
        assert_eq!(apply_edits_into("1😀2", &edits, &mut output), Err(error));
        assert_eq!(output, "unchanged");
    }
}

#[test]
fn structural_patches_nest_and_preserve_exterior_trivia() {
    let source = " /*lead*/ 1 + 2 //tail";
    let tree = parse(source, Default::default());
    let root = tree.root().unwrap();
    let expr = tree.children(root)[0].node().unwrap();
    let token = tree.find_token(root, 10, false).unwrap();
    assert_eq!(
        apply_edits(source, &[TextEdit::node(&tree, expr, "3")]).unwrap(),
        " /*lead*/ 3 //tail"
    );
    assert_eq!(
        apply_edits(source, &[TextEdit::token(&tree, token, "3")]).unwrap(),
        " /*lead*/ 3 + 2 //tail"
    );
    let mut patches = PatchMap::default();
    patches.set(token, Trimmed, Patch::Replace("x"));
    patches.set(expr, Trimmed, Patch::Wrap("(", ")"));
    patches.set(root, Full, Patch::Wrap("<", ">"));
    assert_eq!(
        patches.render(&tree, source).unwrap(),
        "< /*lead*/ (x + 2) //tail>"
    );
    patches.set(token, Full, Patch::Delete);
    assert_eq!(patches.render(&tree, source), Err(EditError::Overlap));
    patches.set(expr, Full, Patch::Delete);
    assert_eq!(patches.render(&tree, source).unwrap(), "<>");
}

#[test]
fn structural_edits_reach_skipped_tokens_and_synthetic_leaves() {
    let source = "f(# 1";
    let tree = parse(source, Default::default());
    let root = tree.root().unwrap();
    let mut patches = PatchMap::default();
    patches.set(
        tree.find_token(root, 2, true).unwrap(),
        Trimmed,
        Patch::Delete,
    );
    let close = tree
        .descendant_tokens(root, false)
        .find(|id| tree.tokens[id.index()].state == dax_core::TokenState::Missing)
        .unwrap();
    patches.set(close, Trimmed, Patch::Replace(")"));
    assert_eq!(patches.render(&tree, source).unwrap(), "f( 1)");
}

#[test]
fn trimmed_ancestors_do_not_absorb_skipped_leading_text() {
    let source = "# 1 + 2";
    let tree = parse(source, Default::default());
    let root = tree.root().unwrap();
    let expr = tree.children(root)[0].node().unwrap();
    let bad = tree.find_token(root, 0, true).unwrap();
    let mut patches = PatchMap::default();
    patches.set(bad, Trimmed, Patch::Delete);
    patches.set(expr, Trimmed, Patch::Replace("9"));
    assert_eq!(patches.render(&tree, source).unwrap(), " 9");
    patches.set(expr, Trimmed, Patch::Wrap("(", ")"));
    patches.set(root, Trimmed, Patch::Wrap("F(", ")"));
    assert_eq!(patches.render(&tree, source).unwrap(), " F((1 + 2))");
}

#[test]
fn missing_token_fixes_render_inside_trimmed_wraps_before_trailing_comments() {
    for tail in ["", " ", " // c\n"] {
        let source = format!("f(1{tail}");
        let tree = parse(&source, Default::default());
        let root = tree.root().unwrap();
        let call = tree.children(root)[0].node().unwrap();
        let close = tree.descendant_tokens(call, false).last().unwrap();
        let mut patches = PatchMap::default();
        patches.set(close, Trimmed, Patch::Replace(")"));
        patches.set(call, Trimmed, Patch::Wrap("IFERROR(", ", 0)"));
        assert_eq!(
            patches.render(&tree, &source).unwrap(),
            format!("IFERROR(f(1), 0){tail}")
        );
    }
}

#[test]
fn deeply_nested_wraps_use_linear_work_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let count = 50_000;
            let source = format!(" /*x*/ {}1 ", "1+".repeat(count));
            let tree = parse(&source, Default::default());
            let mut patches = PatchMap::default();
            for id in tree.descendant_nodes(tree.root().unwrap(), false) {
                if tree.nodes[id.index()].kind == NodeKind::BinaryExpression {
                    patches.set(id, Trimmed, Patch::Wrap("(", ")"));
                }
            }
            let expected = format!(" /*x*/ {}1{} ", "(".repeat(count), "+1)".repeat(count));
            assert_eq!(patches.render(&tree, &source).unwrap(), expected);
            let edits = tree
                .descendant_tokens(tree.root().unwrap(), false)
                .filter(|t| tree.tokens[t.index()].kind == dax_core::TokenKind::PlusToken)
                .map(|id| TextEdit::token(&tree, id, "-"))
                .collect::<Vec<_>>();
            assert_eq!(
                apply_edits(&source, &edits).unwrap(),
                source.replace('+', "-")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn reversed_nonoverlapping_token_edits_match_tree_patches() {
    for length in 1..=64 {
        let source = " [😀] +".repeat(length) + " [끝]";
        let tree = parse(&source, Default::default());
        let mut patches = PatchMap::default();
        let mut edits = Vec::new();
        for id in tree
            .descendant_tokens(tree.root().unwrap(), false)
            .step_by(2)
        {
            patches.set(id, Trimmed, Patch::Replace("[x]"));
            edits.push(TextEdit::token(&tree, id, "[x]"));
        }
        edits.reverse();
        let expected = " [x] +".repeat(length) + " [x]";
        assert_eq!(apply_edits(&source, &edits).unwrap(), expected);
        assert_eq!(patches.render(&tree, &source).unwrap(), expected);
    }
}
