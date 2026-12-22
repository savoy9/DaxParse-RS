use dax_core::{DiagCode, NodeKind, ParseArena, ParseOptions, TokenKind, parse, validate_into};

#[test]
fn precedence_and_recovery_are_stable_across_the_spill_boundary() {
    let expr = "NOT -2^3^4 IN {(1, 2)} && F(,1+,)";
    let shape = |depth: usize| {
        let src = format!("{}{expr}{}", "(".repeat(depth), ")".repeat(depth));
        let tree = parse(&src, ParseOptions::default());
        let mut node = tree.children(tree.root().unwrap())[0].node().unwrap();
        for _ in 0..depth {
            node = tree.children(node)[1].node().unwrap();
        }
        let nodes = tree
            .descendant_nodes(node, false)
            .map(|id| {
                let n = tree.nodes[id.index()];
                (n.kind, n.full_span.start - depth as u32, n.full_span.length)
            })
            .collect::<Vec<_>>();
        let diagnostics = tree
            .diagnostics()
            .map(|d| (d.code, d.span.start - depth as u32, d.span.length))
            .collect::<Vec<_>>();
        (nodes, diagnostics)
    };
    let expected = shape(0);
    assert_eq!(expected.1.len(), 1);
    for depth in 26..=34 {
        assert_eq!(shape(depth), expected, "depth {depth}");
    }
}

#[test]
fn nested_productions_spill_and_resume_on_256_kib() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let depth = 10_000;
            for (open, close, kind) in [
                ("(", ")", NodeKind::ParenthesizedExpression),
                ("F(,", ",)", NodeKind::CallExpression),
                ("- ", "", NodeKind::PrefixUnaryExpression),
                ("NOT ", "", NodeKind::PrefixUnaryExpression),
                ("VAR x = 1 RETURN ", "", NodeKind::VariableExpression),
                ("1 + VAR x = 1 RETURN ", "", NodeKind::VariableExpression),
                ("VAR x = ", " RETURN x", NodeKind::VariableExpression),
                (
                    "1 || 2 && 3 = 4 & 5 + 6 * (",
                    ")",
                    NodeKind::ParenthesizedExpression,
                ),
            ] {
                let src = format!("{}1{}", open.repeat(depth), close.repeat(depth));
                let options = ParseOptions {
                    max_depth: depth as i32,
                    ..Default::default()
                };
                let tree = parse(&src, options);
                assert!(tree.diagnostics.is_empty(), "{open}");
                let mut validation = ParseArena::default();
                validate_into(&src, options, &mut validation);
                assert_eq!(validation.diagnostics, tree.diagnostics, "{open}");
                assert_eq!(tree.to_full_string(tree.root().unwrap(), &src), src);
                assert_eq!(tree.nodes.iter().filter(|n| n.kind == kind).count(), depth);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn parse_walk_and_drop_deep_chains_on_256_kib() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            for (op, count, limit) in [
                ('+', 49_999, 256),
                ('+', 199_999, 256),
                ('^', 10_000, 256),
                ('^', 10_000, 10_000),
            ] {
                let src = format!("{}1", format!("1{op}").repeat(count));
                let options = ParseOptions {
                    max_depth: limit,
                    ..Default::default()
                };
                let tree = parse(&src, options);
                let mut validation = ParseArena::default();
                validate_into(&src, options, &mut validation);
                assert_eq!(validation.diagnostics, tree.diagnostics);
                let root = tree.root().unwrap();
                assert_eq!(tree.to_full_string(root, &src), src);
                let binary = tree
                    .descendant_nodes(root, false)
                    .filter(|n| tree.nodes[n.index()].kind == NodeKind::BinaryExpression)
                    .count();
                let refused = op == '^' && count > limit as usize;
                if refused {
                    assert_eq!(binary, 257);
                    assert_eq!(
                        tree.diagnostics()
                            .map(|d| (d.code, d.span.start, d.span.length))
                            .collect::<Vec<_>>(),
                        [(DiagCode::MaximumNestingDepthExceeded, 514, 1)]
                    );
                } else {
                    assert_eq!(binary, count);
                    assert!(tree.diagnostics().next().is_none());
                }
                let mut spine = tree.children(root)[0].node().unwrap();
                for _ in 0..binary {
                    let parts = tree.children(spine);
                    assert_eq!(tree.nodes[spine.index()].kind, NodeKind::BinaryExpression);
                    spine = parts[if op == '^' { 2 } else { 0 }].node().unwrap();
                }
                assert_eq!(tree.ancestors(spine).count(), binary + 1);
                assert_eq!(tree.descendant_tokens(root, true).count(), 2 * count + 2);
                let mut prev = None;
                for token in tree.descendant_tokens(root, false) {
                    assert_eq!(tree.prev_token(token, true), prev);
                    if let Some(p) = prev {
                        assert_eq!(tree.next_token(p, true), Some(token));
                    }
                    prev = Some(token);
                }
                assert_eq!(tree.next_token(prev.unwrap(), true), None);
                let eof = tree.find_token(root, src.len() as u32, false).unwrap();
                assert_eq!(tree.tokens[eof.index()].kind, TokenKind::EndOfFileToken);
                for pos in [0, src.len() as u32 - 1] {
                    let token = tree.find_token(root, pos, true).unwrap();
                    let t = tree.tokens[token.index()];
                    assert_eq!(t.kind, TokenKind::IntegerLiteralToken);
                    assert_eq!(t.span.start, pos);
                    assert!(tree.find_node(root, t.span, true, true).is_some());
                }
                assert_eq!(tree.trimmed_span(root).text(&src), src);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
