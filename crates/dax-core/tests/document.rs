use dax_core::syntax::{Call, ReferenceUse, SlotState::*};
use dax_core::{Document, DocumentError, ParseOptions, SourceKind::*};

#[test]
fn slot_state_and_context() {
    for (source, states) in [
        ("F()", vec![]),
        ("F(1,,3)", vec![Present, Omitted, Present]),
        ("F(1,", vec![Present, Missing]),
        ("F(1+,2)", vec![Recovered, Present]),
    ] {
        let doc = Document::parse(source.into(), Default::default()).unwrap();
        let args = doc
            .root()
            .walk::<Call>()
            .named("f")
            .next()
            .unwrap()
            .arguments();
        assert_eq!(args.iter().map(|a| a.state()).collect::<Vec<_>>(), states);
        assert!(args.get(args.len()).is_none());
    }
    let doc = Document::parse("DIVIDE([Net], T[X].[Date])".into(), Default::default()).unwrap();
    let call = doc.root().walk::<Call>().next().unwrap();
    let first = call.arguments().get(0).unwrap().expression().unwrap();
    let uses = first.walk::<ReferenceUse>().collect::<Vec<_>>();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].text(), "[Net]");
    let r = doc.root().walk::<ReferenceUse>().named("x").next().unwrap();
    assert_eq!(r.member().text(), "[X]");
    assert_eq!(r.qualifier().unwrap().text(), "T");
    assert_eq!(r.member().walk::<ReferenceUse>().count(), 0);
    assert_eq!(
        doc.root()
            .walk::<dax_core::syntax::Variation>()
            .next()
            .unwrap()
            .suffix()
            .walk::<ReferenceUse>()
            .count(),
        0
    );
}

#[test]
fn direct_query_roles() {
    use dax_core::syntax::{Query as QueryView, RowConstructor, TableConstructor};
    let doc = Document::parse(
        "EVALUATE {(1,2), (3,4)} ORDER BY [x] DESC START AT 1 EVALUATE {{5}}".into(),
        ParseOptions {
            source_kind: Query,
            ..Default::default()
        },
    )
    .unwrap();
    let query = doc.root().walk::<QueryView>().next().unwrap();
    let mut statements = query.evaluations();
    let first = statements.next().unwrap();
    let rows = first
        .table()
        .walk::<TableConstructor>()
        .next()
        .unwrap()
        .elements();
    assert_eq!(rows.len(), 2);
    let row = rows
        .get(1)
        .unwrap()
        .walk::<RowConstructor>()
        .next()
        .unwrap();
    assert_eq!(row.elements().get(0).unwrap().text(), "3");
    assert_eq!(
        first
            .order_by()
            .unwrap()
            .items()
            .next()
            .unwrap()
            .direction()
            .unwrap()
            .text(),
        "DESC"
    );
    assert_eq!(
        first
            .start_at()
            .unwrap()
            .expressions()
            .next()
            .unwrap()
            .text(),
        "1"
    );
    assert_eq!(statements.next().unwrap().table().text(), "{{5}}");
}

#[test]
fn contextual_binding() {
    use dax_core::syntax::{Function, Variable};
    let doc = Document::parse("VAR x = 1 RETURN F(x)".into(), Default::default()).unwrap();
    let x = doc.root().walk::<Variable>().named("X").next().unwrap();
    let call = doc.root().walk::<Call>().next().unwrap();
    assert_eq!(
        call.walk::<ReferenceUse>()
            .named("x")
            .next()
            .unwrap()
            .declaration(),
        Some(*x)
    );
    let doc = Document::parse(
        "DEFINE FUNCTION My.F = (x: INT64 = 1) => x + @p EVALUATE My.F(2)".into(),
        ParseOptions {
            source_kind: Query,
            ..Default::default()
        },
    )
    .unwrap();
    let f = doc.root().walk::<Function>().named("my.f").next().unwrap();
    let p = f.body().parameters().get(0).unwrap();
    assert_eq!(p.hints().next().unwrap().text(), "INT64");
    assert_eq!(p.default_value().unwrap().text(), "1");
    assert_eq!(
        f.body()
            .walk::<ReferenceUse>()
            .next()
            .unwrap()
            .declaration(),
        Some(*p)
    );
    assert_eq!(doc.root().walk::<ReferenceUse>().named("My.F").count(), 1);
}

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
        let spans: Vec<_> = doc
            .root()
            .walk::<ReferenceUse>()
            .map(|r| r.span())
            .collect();
        assert_eq!(
            spans,
            doc.references().iter().map(|r| r.span).collect::<Vec<_>>(),
            "{row}"
        );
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
