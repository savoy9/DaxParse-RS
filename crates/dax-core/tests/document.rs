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
    for row in include_str!("../../../fixtures/documents.tsv").lines() {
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
