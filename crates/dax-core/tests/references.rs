use dax_core::{NodeKind, ParseOptions, ReferenceKind::*, SourceKind, parse};

#[test]
fn variable_uses_resolve_to_exact_declarations_in_lexical_order() {
    for (source, expected) in [
        (
            "EVALUATE { VAR v = 3 RETURN v + VAR x = 4 RETURN x }",
            &[0, 1][..],
        ),
        (
            "DEFINE VAR x = 1 EVALUATE F(2 * VAR x = x RETURN x + 1, x)",
            &[0, 1, 0],
        ),
        (
            r#"DEFINE VAR X = 1 EVALUATE ROW("a", VAR X = 2 RETURN X, "b", X)"#,
            &[1, 0],
        ),
        (
            "DEFINE VAR X = 1 EVALUATE F(VAR x = X + 1 VAR X = x RETURN X, x, @X, X(), 'X', [X], X[C])",
            &[0, 1, 2, 0, 0],
        ),
        ("DEFINE VAR a=b VAR b=3 EVALUATE {a}", &[1, 0]),
        ("EVALUATE {VAR a=b VAR b=3 RETURN a}", &[0]),
        (
            "DEFINE VAR X = 1 FUNCTION F = (x: INT64 = X, y = x) => X + y EVALUATE X",
            &[0, 1, 1, 2, 0],
        ),
    ] {
        let tree = parse(
            source,
            ParseOptions {
                source_kind: SourceKind::Query,
                ..Default::default()
            },
        );
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        let declarations: Vec<_> = tree
            .descendant_nodes(tree.root().unwrap(), false)
            .filter(|n| {
                matches!(
                    tree.nodes[n.index()].kind,
                    NodeKind::VariableDeclaration
                        | NodeKind::QueryVariableDefinition
                        | NodeKind::Parameter
                )
            })
            .collect();
        let actual: Vec<_> = tree
            .references(source)
            .filter_map(|r| {
                assert_eq!(r.declaration.is_some(), r.kind == Variable);
                r.declaration
            })
            .collect();
        assert_eq!(
            actual,
            expected
                .iter()
                .map(|&i| declarations[i])
                .collect::<Vec<_>>(),
            "{source}"
        );
    }
}

#[test]
fn variations_keep_the_base_column_reference_without_a_measure() {
    for (base, separator, name) in [
        ("'Fact'[EstimatedCloseDate]", ".", "[Date]"),
        ("Fact[EstimatedCloseDate]", " /* base */ . ", "[Month]"),
    ] {
        let src = &format!("{base}{separator}{name}");
        let tree = parse(src, Default::default());
        assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
        let root = tree.root().unwrap();
        assert_eq!(tree.to_full_string(root, src), *src);
        let variation = tree.expression(root).unwrap();
        let (qualified, suffix) = tree.variation(variation).unwrap();
        assert_eq!(tree.nodes[suffix.index()].kind, NodeKind::BracketedName);
        assert_eq!(tree.trimmed_span(suffix).text(src), name);
        let mut refs = tree.references(src);
        let column = refs.next().unwrap();
        assert_eq!(column.kind, Column);
        assert_eq!(column.qualifier.as_deref(), Some("Fact"));
        assert_eq!(column.name, "EstimatedCloseDate");
        assert_eq!(column.node, qualified);
        assert_eq!(tree.trimmed_span(column.node).text(src), base);
        assert!(refs.next().is_none());
    }
}

#[test]
fn reusable_comment_output_is_unchanged_when_the_lexer_stops_early() {
    use dax_core::{DiagCode, LexOptions, lex};
    let source = "/* start */1// tail";
    let mut out = String::from("previous");
    let partial = lex(
        source,
        LexOptions {
            max_elements: 2,
            ..Default::default()
        },
    );
    assert_eq!(
        partial.strip_comments_into(source, &mut out),
        Err(DiagCode::ElementCountExceeded)
    );
    assert_eq!(out, "previous");
    lex(source, Default::default())
        .strip_comments_into(source, &mut out)
        .unwrap();
    assert_eq!(out, "1");
    lex("42", Default::default())
        .strip_comments_into("42", &mut out)
        .unwrap();
    assert_eq!(out, "42");
}

#[test]
fn quoting_and_comment_removal_round_trip_reference_values() {
    for table in ["O'Brien", "Été", "😀", "/* not a comment */"] {
        for member in ["a]b", "漢字", "//", "]]"] {
            let left = dax_core::quote_table_name(table);
            let right = dax_core::quote_bracketed_name(member);
            let source = format!("{left}/* here */{right}");
            let tree = parse(&source, Default::default());
            assert_eq!(tree.without_comments(&source), format!("{left}{right}"));
            let mut refs = tree.references(&source);
            let r = refs.next().unwrap();
            assert_eq!(r.qualifier.as_deref(), Some(table));
            assert_eq!(r.name, member);
            assert!(refs.next().is_none());
        }
    }
}

#[test]
fn references_decode_names_and_exclude_headers_and_track_locally_bound_names() {
    let source = "DEFINE MEASURE 'Sales'[Total] = SUM('O''Brien'[a]]b]) VAR v = [Total] EVALUATE Demo.F('Sales', V, @p, VAR x = x RETURN X, x)";
    let tree = parse(
        source,
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    );
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
    let refs = tree.references(source).collect::<Vec<_>>();
    let actual = refs
        .iter()
        .map(|r| (r.kind, r.qualifier.as_deref(), r.name.as_ref()))
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            (Function, None, "SUM"),
            (Column, Some("O'Brien"), "a]b"),
            (Measure, None, "Total"),
            (Function, None, "Demo.F"),
            (Table, None, "Sales"),
            (Variable, None, "V"),
            (Parameter, None, "p"),
            (Table, None, "x"),
            (Variable, None, "X"),
            (Table, None, "x"),
        ]
    );
    assert_eq!(
        tree.trimmed_span(refs[1].node).text(source),
        "'O''Brien'[a]]b]"
    );
}

#[test]
fn axis_labels_are_not_references_but_group_and_order_expressions_are() {
    let src = "EVALUATE 'Sales' WITH VISUAL SHAPE AXIS ROWS GROUP 'Date'[Year] ORDER BY [Year] AXIS 'Columns' GROUP [Region]";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    );
    assert!(tree.diagnostics.is_empty());
    let refs = tree
        .references(src)
        .map(|r| (r.kind, r.name.into_owned()))
        .collect::<Vec<_>>();
    assert_eq!(
        refs,
        [
            (Table, "Sales".into()),
            (Column, "Year".into()),
            (Measure, "Year".into()),
            (Measure, "Region".into())
        ]
    );
}

#[test]
fn table_and_udf_introducers_can_own_pending_directives() {
    for (kind, src) in [
        (SourceKind::UdfBody, "() => /* @tag */ F()"),
        (SourceKind::Expression, "{ /* @tag */ F() }"),
    ] {
        let tree = parse(
            src,
            ParseOptions {
                source_kind: kind,
                ..Default::default()
            },
        );
        let call = tree
            .descendant_nodes(tree.root().unwrap(), false)
            .find(|n| tree.nodes[n.index()].kind == NodeKind::CallExpression)
            .unwrap();
        assert_eq!(
            tree.preceding_comments(call, src)
                .map(|c| c.span.text(src))
                .collect::<Vec<_>>(),
            ["/* @tag */"]
        );
    }
}

#[test]
fn reusable_references_restore_shadowed_bindings_across_spills() {
    let mut src = String::new();
    for i in 0..64 {
        src.push_str(&format!("VAR v{i} = 1 "));
    }
    src.push_str("RETURN F(VAR V17 = v17 VAR v17 = V17 RETURN v17, v17, V0)");
    let tree = parse(&src, Default::default());
    assert!(tree.diagnostics.is_empty());
    let root = tree.root().unwrap();
    let vars = tree
        .descendant_nodes(root, false)
        .filter(|id| tree.nodes[id.index()].kind == NodeKind::VariableDeclaration)
        .collect::<Vec<_>>();
    let mut out = Vec::with_capacity(6);
    tree.references_into(root, &src, &mut out);
    assert_eq!(out, tree.references(&src).collect::<Vec<_>>());
    assert_eq!(
        out.iter().filter_map(|r| r.declaration).collect::<Vec<_>>(),
        [vars[17], vars[64], vars[65], vars[17], vars[0]]
    );
    tree.references_into(vars[64], &src, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, Table);
}

#[test]
fn many_bindings_keep_outer_names_visible_after_shadowing() {
    use std::fmt::Write;
    let mut src = String::new();
    for i in 0..10_000 {
        write!(src, "VAR v{i} = T ").unwrap();
    }
    src.push_str("RETURN F(VAR V0 = 1 RETURN v0, V0, v9999)");
    let tree = parse(&src, Default::default());
    assert!(tree.diagnostics.is_empty());
    let mut refs = tree.references(&src);
    assert!(refs.by_ref().take(10_000).all(|r| r.kind == Table));
    assert_eq!(
        refs.map(|r| r.kind).collect::<Vec<_>>(),
        [Function, Variable, Variable, Variable]
    );
}

#[test]
fn preceding_directives_cross_an_introducer_not_an_earlier_declaration() {
    let src = "DEFINE // @tag first\n VAR x = 1 // @tag previous\n // @tag second\n VAR y = /* @tag init */ F(x, // @tag argument\n G()) EVALUATE y";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    );
    let mut actual = Vec::new();
    for n in tree.descendant_nodes(tree.root().unwrap(), false) {
        if matches!(
            tree.nodes[n.index()].kind,
            NodeKind::QueryVariableDefinition | NodeKind::CallExpression
        ) {
            actual.push(
                tree.preceding_comments(n, src)
                    .map(|c| c.span.text(src))
                    .collect::<Vec<_>>(),
            );
        }
    }
    assert_eq!(
        actual,
        [
            vec!["// @tag first"],
            vec!["// @tag second"],
            vec!["/* @tag init */"],
            vec!["// @tag argument"]
        ]
    );
}

#[test]
fn stripping_comments_keeps_strings_whitespace_and_line_endings() {
    let src = "/// doc\r\n\"//\" /* /* */ */ + [--] -- end\n";
    let tree = parse(src, Default::default());
    assert_eq!(tree.without_comments(src), "\r\n\"//\"  + [--] \n");
    let src = "\"/* not trivia */\"";
    assert!(matches!(
        parse(src, Default::default()).without_comments(src),
        std::borrow::Cow::Borrowed(_)
    ));
}

#[test]
fn references_and_positions_are_stack_safe_on_long_inputs() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let source = " /*c*/ [😀]+\n".repeat(50_000) + "1";
            let tree = parse(&source, Default::default());
            assert_eq!(
                tree.references(&source)
                    .filter(|r| r.kind == Measure)
                    .count(),
                50_000
            );
            let text = tree.without_comments(&source);
            assert_eq!(text, "  [😀]+\n".repeat(50_000) + "1");
            let index = dax_core::LineIndex::new(&text);
            assert_eq!(index.position(text.len() as u32), Some((50_001, 2)));
            assert_eq!(index.byte_offset(50_001, 2), Some(text.len() as u32));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn lambda_bindings_and_formula_targets_do_not_become_inputs() {
    for (source_kind, source, expected) in [
        (
            SourceKind::UdfBody,
            "(x: INT64) => X + [M]",
            vec![Variable, Measure],
        ),
        (
            SourceKind::FormulaDefinition,
            "Sales[M] = [M]",
            vec![Measure],
        ),
        (SourceKind::FormulaDefinition, "Sales[M]", vec![Column]),
        (
            SourceKind::Expression,
            "A /* gap */ . B (T[C])",
            vec![Function, Column],
        ),
    ] {
        let tree = parse(
            source,
            ParseOptions {
                source_kind,
                ..Default::default()
            },
        );
        assert_eq!(
            tree.references(source).map(|r| r.kind).collect::<Vec<_>>(),
            expected
        );
        if source.starts_with("A ") {
            assert_eq!(tree.references(source).next().unwrap().name, "A.B");
        }
    }
}
