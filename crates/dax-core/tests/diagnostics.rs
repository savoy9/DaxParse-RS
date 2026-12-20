use dax_core::{ParseOptions, SourceKind, Utf16Mapper, parse};

#[test]
fn diagnostic_recovery_matches_oracle_order_and_utf16_spans() {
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
        let tree = parse(
            source,
            ParseOptions {
                source_kind,
                max_depth,
                ..Default::default()
            },
        );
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
