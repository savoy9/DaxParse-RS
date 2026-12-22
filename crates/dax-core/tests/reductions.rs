use dax_core::{ParseArena, ParseOptions, ReducedReferences, SourceKind, parse};

#[test]
fn names_scopes_and_recovery_survive_frame_boundaries() {
    let mut scratch = ReducedReferences::default();
    let mut diagnostics = ParseArena::default();
    let mut check = |kind, source: &str| {
        let options = ParseOptions {
            source_kind: kind,
            ..Default::default()
        };
        let tree = parse(source, options);
        let actual = scratch.extract(source, options, &mut diagnostics);
        assert_eq!(diagnostics.diagnostics, tree.diagnostics, "{source}");
        assert!(diagnostics.tokens.is_empty() && diagnostics.nodes.is_empty());
        let expected = tree.references(source).map(|r| {
            let span = tree.trimmed_span(r.node);
            (r, span)
        });
        assert_eq!(
            actual.collect::<Vec<_>>(),
            expected.collect::<Vec<_>>(),
            "{source}"
        );
    };
    check(
        SourceKind::Query,
        "DEFINE VAR x = [X] FUNCTION F = (x = X, y = x) => x + y EVALUATE F(VAR x = x RETURN X, x, @x, 'x', x[A])",
    );
    check(
        SourceKind::FormulaDefinition,
        "Sales[Net] = Demo /*a*/ . F('O''Brien' /*x*/ [a]]b], @p)",
    );
    check(
        SourceKind::UdfBody,
        "(x: VAL VAL ANYREF more more, y=x) => f(x, y, a..b(), .c(), t.x[Y], 'q'(), [foo",
    );
    check(
        SourceKind::Expression,
        &format!("{}v{}", "VAR v=1 RETURN F(".repeat(80), ")".repeat(80)),
    );
    check(
        SourceKind::Expression,
        &format!(
            "{}- VAR v = v RETURN v + T[C].[Date]{}",
            "VAR v=1 RETURN F(".repeat(80),
            ", v)".repeat(80)
        ),
    );
    check(
        SourceKind::Query,
        "x+ # => EVALUATE 'O''Brien'[a]]b] /* open",
    );
}
