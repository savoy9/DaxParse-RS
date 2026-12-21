use dax_core::{
    DiagCode, MAX_LEXICAL_ELEMENTS, ParseArena, ParseOptions, SourceKind, Utf16Mapper, parse,
    parse_into, validate_into,
};

#[test]
fn validation_counts_trivia_without_allocating_it() {
    let mut arena = ParseArena::default();
    let options = ParseOptions::default();
    for source in ["  /* open", "1\n  /* open", "# /* open"] {
        validate_into(source, options, &mut arena);
        assert_eq!(arena.diagnostics, parse(source, options).diagnostics);
        assert_eq!(arena.trivia.capacity(), 0);
    }

    let mut source = " \n".repeat(MAX_LEXICAL_ELEMENTS as usize / 2);
    source.push_str("/* open");
    validate_into(&source, options, &mut arena);
    assert_eq!(arena.trivia.capacity(), 0);
    let last = arena.diagnostics.last().unwrap();
    assert_eq!(last.code, DiagCode::ElementCountExceeded);
    assert_eq!(last.span.text(&source), "/* open");
}

#[test]
fn diagnostic_recovery_matches_oracle_order_and_utf16_spans() {
    let mut validation = ParseArena::default();
    for row in include_str!("../../../fixtures/diagnostics.tsv")
        .lines()
        .skip(1)
    {
        let mut fields = row.split('\t');
        let source_kind = match fields.next().unwrap() {
            "Expression" => SourceKind::Expression,
            "Query" => SourceKind::Query,
            "UdfBody" => SourceKind::UdfBody,
            kind => panic!("unexpected fixture kind: {kind}"),
        };
        let max_depth = fields.next().unwrap().parse().unwrap();
        let source = fields.next().unwrap();
        let expected = fields.next().unwrap();
        let options = ParseOptions {
            source_kind,
            max_depth,
            ..Default::default()
        };
        let tree = parse(source, options);
        validate_into(source, options, &mut validation);
        assert_eq!(validation.diagnostics, tree.diagnostics, "{source}");
        let mapper = Utf16Mapper::new(source);
        let actual = tree
            .diagnostics()
            .map(|d| {
                assert_eq!(d.severity, d.code.severity());
                let (start, len) = mapper.span_to_utf16(d.span).unwrap();
                format!("{}:{start}:{len}", d.code.as_str())
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(actual, expected, "{source}");
    }
}

#[test]
fn validation_reuses_arena_without_tree_or_owners() {
    let mut arena = ParseArena::default();
    for (source_kind, source, max_depth) in [
        (SourceKind::Query, "DEFINE VAR x =", 256),
        (SourceKind::Query, "# ? EVALUATE 1", 256),
        (SourceKind::UdfBody, "(x: scalar val scalar)=> x", 256),
        (SourceKind::UdfBody, "  /* open", 0),
        (SourceKind::Expression, "f(g(1))", 1),
        (SourceKind::Expression, "1 + # .q.. /* open", 256),
        (SourceKind::Expression, "SUM('Sales'[Amount])", 256),
    ] {
        let options = ParseOptions {
            source_kind,
            max_depth,
            ..Default::default()
        };
        validate_into(source, options, &mut arena);
        assert!(arena.root().is_none() && arena.children.is_empty());
        assert!(arena.tokens.is_empty() && arena.trivia.is_empty() && arena.skipped.is_empty());
        assert!(arena.diagnostic_owners.is_empty());
        let diagnostics = arena.diagnostics.clone();
        parse_into(source, options, &mut arena);
        assert_eq!(diagnostics, arena.diagnostics, "{source}");
    }
}
