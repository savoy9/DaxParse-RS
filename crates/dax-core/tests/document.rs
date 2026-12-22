use dax_core::{Document, DocumentError, ParseOptions, SourceKind::*};

#[test]
fn independent_revisions_and_strict_diagnostics() {
    let kinds = [
        Expression,
        Measure,
        CalculatedColumn,
        CalculatedTable,
        CalculationItem,
        FormatStringExpression,
        RowLevelSecurity,
        DetailRows,
        DataCoverage,
        UdfBody,
        Query,
        VisualCalculation,
        FormulaDefinition,
    ];
    for row in include_str!("../fixtures/documents.tsv").lines() {
        let mut fields = row.split('\t');
        let kind = fields.next().unwrap();
        let text = fields.next().unwrap().to_owned();
        let ptr = text.as_ptr();
        let valid = fields.next() == Some("true");
        let source_kind = *kinds.iter().find(|k| format!("{k:?}") == kind).unwrap();
        let options = ParseOptions {
            source_kind,
            ..Default::default()
        };
        let mut doc = Document::parse(text, options).unwrap();
        let mut rebuilt = String::new();
        for t in doc.root().tokens() {
            for v in t.leading_trivia() {
                rebuilt.push_str(v.text());
            }
            rebuilt.push_str(t.text());
            for v in t.trailing_trivia() {
                rebuilt.push_str(v.text());
            }
        }
        assert_eq!(rebuilt, doc.source());
        assert_eq!(doc.source().as_ptr(), ptr);
        assert_eq!(doc.is_valid(), valid, "{row}");
        doc.update(doc.source().to_owned()).unwrap();
        let copy = doc.snapshot();
        assert_eq!((doc.revision(), copy.revision()), (1, 0));
        assert_eq!(copy.options(), options);
        let issues = doc.diagnostics().to_owned();
        doc.update("(".into()).unwrap();
        match copy.into_strict() {
            Ok(_) => assert!(valid),
            Err(DocumentError::SyntaxRejected(d)) => assert!(!valid && d == issues),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn structure_and_coordinates() {
    use dax_core::syntax::{Name, NodeView};
    let doc = Document::parse("/*😀*/[A]]b]\r\n".into(), Default::default()).unwrap();
    assert!(doc.token_at(3).is_err());
    let n = doc.root().walk::<Name>().named("a]B").next().unwrap();
    assert_eq!(*n, doc.token_at(8).unwrap().parent());
    assert_eq!(n.ancestors::<NodeView>().next(), Some(doc.root()));
    assert_ne!(doc.root(), doc.snapshot().root());
    let doc = Document::parse("1 garbage".into(), Default::default()).unwrap();
    let skipped = doc.token_at(2).unwrap().parent();
    let eof = doc.token_at(9).unwrap();
    assert_eq!(skipped.owner_token(), Some(eof));
    assert_eq!(
        eof.leading_trivia().next().unwrap().structure(),
        Some(skipped)
    );
}
