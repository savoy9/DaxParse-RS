use dax_core::{NodeId, NodeKind as N, ParseArena, ParseOptions, SourceKind, parse};

fn first(tree: &ParseArena, kind: N) -> NodeId {
    tree.descendant_nodes(tree.root().unwrap(), false)
        .find(|n| tree.nodes[n.index()].kind == kind)
        .unwrap()
}

fn query(source: &str) -> ParseArena {
    let tree = parse(
        source,
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    );
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
    tree
}

#[test]
fn calls_preserve_positions_but_skip_omissions_for_expression_iteration() {
    let source = "F(1,,3)";
    let tree = parse(source, Default::default());
    let call = first(&tree, N::CallExpression);
    let text = |n| tree.trimmed_span(n).text(source);
    assert_eq!(text(tree.callee(call).unwrap()), "F");
    for id in [call, tree.argument_list(call).unwrap()] {
        assert_eq!(tree.arguments(id).map(text).collect::<Vec<_>>(), ["1", "3"]);
        assert_eq!(
            tree.argument_slots(id)
                .map(|n| n.map(text))
                .collect::<Vec<_>>(),
            [Some("1"), None, Some("3")]
        );
        let (open, close) = tree.delimiters(id).unwrap();
        assert_eq!((open.text(source), close.text(source)), ("(", ")"));
    }
    let tree = parse("F()", Default::default());
    assert_eq!(
        tree.argument_slots(first(&tree, N::CallExpression)).count(),
        0
    );
    let tree = parse("F(,G(),", Default::default());
    let call = first(&tree, N::CallExpression);
    assert_eq!(tree.delimiters(call).unwrap().1.length, 0);
    assert_eq!(tree.argument_slots(call).next(), Some(None));
    assert_eq!(tree.arguments(call).count(), 2); // Nested call and recovered MissingExpression.
}

#[test]
fn directions_ignore_trivia_and_do_not_leak_between_items() {
    let source = "EVALUATE {(T[X])} ORDER BY [X] /* note */ DESC, [Y]";
    let tree = query(source);
    let statement = first(&tree, N::EvaluateStatement);
    let table = tree.expression(statement).unwrap();
    let inner = tree
        .expression(tree.elements(table).next().unwrap())
        .unwrap();
    let (qualifier, member) = tree.qualified_name(inner).unwrap();
    let text = |id| tree.trimmed_span(id).text(source);
    assert_eq!((text(qualifier), text(member)), ("T", "[X]"));
    for id in [statement, first(&tree, N::OrderByClause)] {
        let mut items = tree
            .order_by_items(id)
            .map(|n| tree.order_by_item(n).unwrap());
        let item = items.next().unwrap();
        assert_eq!(text(item.expression), "[X]");
        assert_eq!(
            tree.tokens[item.direction_token.unwrap().index()]
                .span
                .text(source),
            "DESC"
        );
        assert_eq!(items.next().unwrap().direction_token, None);
        assert!(items.next().is_none());
    }
}

#[test]
fn declarations_distinguish_targets_defaults_initializers_and_annotations() {
    let source = "DEFINE VAR x = 0 MEASURE T[M] = 1 FORMAT_STRING = \"0\" COLUMN T[C] = 2 TABLE T = {3} MPARAMETER p = 4 ENTITY e = 5 FUNCTION F = (a: INT64 = 6, b) => a EVALUATE VAR y = x RETURN y";
    let tree = query(source);
    let parts = |n| {
        let d = tree.declaration(n).unwrap();
        let name = match d.name.node() {
            Some(id) => tree.trimmed_span(id),
            None => tree.tokens[d.name.token().unwrap().index()].span,
        };
        (
            name.text(source),
            d.initializer.map(|v| tree.trimmed_span(v).text(source)),
        )
    };
    assert_eq!(
        tree.declarations(first(&tree, N::DefineSection))
            .map(parts)
            .collect::<Vec<_>>(),
        [
            ("x", Some("0")),
            ("T[M]", Some("1")),
            ("T[C]", Some("2")),
            ("T", Some("{3}")),
            ("p", Some("4")),
            ("e", Some("5")),
            ("F", Some("(a: INT64 = 6, b) => a")),
        ]
    );
    assert_eq!(
        tree.declarations(first(&tree, N::ParameterList))
            .map(parts)
            .collect::<Vec<_>>(),
        [("a", Some("6")), ("b", None)]
    );
    let vars = first(&tree, N::VariableExpression);
    assert_eq!(
        parts(tree.declarations(vars).next().unwrap()),
        ("y", Some("x"))
    );
    for id in [vars, first(&tree, N::ReturnClause)] {
        assert_eq!(
            tree.trimmed_span(tree.return_expression(id).unwrap())
                .text(source),
            "y"
        );
    }
}
