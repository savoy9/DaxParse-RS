use dax_core::syntax::{Call, ReferenceUse, SlotState::*};
use dax_core::{Document, DocumentError, ParseOptions, SourceKind::*};

#[test]
fn contextual_controls_have_typed_order_without_spurious_references() {
    use dax_core::syntax::{AxisPair, SortDirection};
    let src = "F(rows /*a*/ COLUMNS, dEsC BLANKS FIRST, columns ROWS, ASC blanks LAST)";
    let doc = Document::parse(src.into(), Default::default()).unwrap();
    assert!(doc.diagnostics().is_empty());
    let call = doc.root().walk::<Call>().next().unwrap();
    assert_eq!(call.arguments().len(), 4);
    assert!(call.arguments().iter().all(|a| a.state() == Present));
    let axes = call.walk::<AxisPair>().collect::<Vec<_>>();
    assert_eq!(axes[0].text(), "rows /*a*/ COLUMNS");
    assert!(axes[0].rows_first());
    assert!(!axes[1].rows_first());
    let order = call
        .walk::<SortDirection>()
        .map(|s| (s.descending(), s.blanks_first()))
        .collect::<Vec<_>>();
    assert_eq!(order, [(true, true), (false, false)]);
    assert_eq!(doc.references().len(), 1);
    let doc = Document::parse(
        "DATEADD(T[X],1,MONTH,EXTENDING,BLANKS)".into(),
        Default::default(),
    )
    .unwrap();
    assert!(doc.diagnostics().is_empty());
    let slot = doc
        .root()
        .walk::<Call>()
        .next()
        .unwrap()
        .arguments()
        .get(4)
        .unwrap();
    assert_eq!(
        slot.expression().unwrap().kind(),
        dax_core::NodeKind::IdentifierName
    );
}

#[test]
fn slot_state_and_context() {
    for (source, states) in [
        ("F()", vec![]),
        ("F(1,,3)", vec![Present, Omitted, Present]),
        ("F(1,", vec![Present, Missing]),
        ("F(1+,2)", vec![Recovered, Present]),
        ("F(1 2,3)", vec![Recovered, Present]),
        ("F(1 2)", vec![Recovered]),
        ("F(1 2", vec![Recovered]),
        ("F(1 2,3 4", vec![Recovered, Recovered]),
        ("F(1 2,3", vec![Recovered, Present]),
        ("F(1,2", vec![Present, Present]),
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
    let broken = Document::parse("..Foo()".into(), Default::default()).unwrap();
    assert_eq!(broken.root().walk::<Call>().named("Foo").count(), 0);
    assert_eq!(broken.root().walk::<Call>().named("..foo").count(), 1);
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
fn splice_matrix() {
    for line in include_str!("../fixtures/splices.tsv").lines() {
        let parts: Vec<_> = line.split('\t').collect();
        let mut doc = Document::parse(parts[0].into(), Default::default()).unwrap();
        let list = doc.root().walk::<Call>().next().unwrap().arguments();
        let texts: Vec<_> = parts[3].split('|').filter(|t| !t.is_empty()).collect();
        let edit = list.splice(parts[1].parse().unwrap(), parts[2].parse().unwrap(), &texts);
        match edit {
            Ok(edit) => {
                doc.apply_edits(&[edit]).unwrap();
                assert_eq!(doc.source(), parts[4], "{line}");
            }
            Err(e) => assert_eq!(format!("{e:?}"), parts[4], "{line}"),
        }
    }
}

#[test]
fn transactions_keep_identity_and_original_coordinates() {
    use dax_core::{DocumentError::*, Edit, TextSpan, syntax::RowConstructor};
    let parse = |s: &str| Document::parse(s.into(), Default::default()).unwrap();
    let mut doc = parse("DIVIDE([Net], [Units], /* keep */ 0)");
    let fallback = doc
        .root()
        .walk::<Call>()
        .next()
        .unwrap()
        .arguments()
        .get(2)
        .unwrap()
        .expression()
        .unwrap();
    let edit = fallback.replace_with("BLANK()");
    assert_eq!(
        doc.snapshot().apply_edits(core::slice::from_ref(&edit)),
        Err(ForeignDocument)
    );
    doc.apply_edits(core::slice::from_ref(&edit)).unwrap();
    assert_eq!(doc.source(), "DIVIDE([Net], [Units], /* keep */ BLANK())");
    let raw = |i, n, s: &str| {
        Edit::raw(
            TextSpan {
                start: i,
                length: n,
            },
            s,
        )
    };
    assert_eq!(doc.apply_edits(&[raw(0, 1, ""), edit]), Err(StaleRevision));
    assert_eq!(doc.revision(), 1);
    let old = parse("1").root().replace_with("2");
    assert_eq!(parse("1").apply_edits(&[old]), Err(ForeignDocument));
    let mut doc = parse("F(1,,3)");
    let slots = doc.root().walk::<Call>().next().unwrap().arguments();
    let noop = slots.splice(0, 0, &[]).unwrap();
    let conflict = [
        slots.splice(0, 1, &[]).unwrap(),
        slots.splice(2, 1, &[]).unwrap(),
    ];
    let copy = slots
        .get(0)
        .unwrap()
        .replace_with(slots.get(2).unwrap().text());
    assert_eq!(doc.apply_edits(&conflict), Err(Conflict));
    assert_eq!(
        doc.apply_edits(&[conflict[0].clone(), raw(1, 1, "")]),
        Err(Conflict)
    );
    doc.apply_edits(&[noop.clone(), raw(2, 0, "")]).unwrap();
    assert_eq!(doc.revision(), 0);
    doc.apply_edits(&[copy, raw(2, 0, "+"), raw(2, 0, "-")])
        .unwrap();
    assert_eq!(doc.source(), "F(+-3,,3)");
    assert_eq!(doc.apply_edits(&[noop]), Err(StaleRevision));
    let row = parse("(1,2)");
    assert!(matches!(
        row.root()
            .walk::<RowConstructor>()
            .next()
            .unwrap()
            .elements()
            .splice(0, 1, &[]),
        Err(UnsupportedSplice)
    ));
    let edit = doc.root().replace_with("F(");
    doc.apply_edits(&[edit]).unwrap();
    assert_eq!(doc.diagnostics(), parse("F(").diagnostics());
}

#[test]
fn splices_reserve_only_their_lists() {
    use dax_core::{Edit, TextSpan};
    let mut doc = Document::parse("F()+G()".into(), Default::default()).unwrap();
    let splice = |name, value| {
        doc.root()
            .walk::<Call>()
            .named(name)
            .next()
            .unwrap()
            .arguments()
            .splice(0, 0, &[value])
            .unwrap()
    };
    let f = splice("F", "1");
    let g = splice("G", "2");
    let insert = |start, text: &str| Edit::raw(TextSpan { start, length: 0 }, text);
    assert_eq!(
        doc.apply_edits(&[g.clone(), insert(2, "3"), f.clone()]),
        Err(DocumentError::Conflict)
    );
    doc.apply_edits(&[g, insert(3, " "), insert(2, ""), f, insert(1, " ")])
        .unwrap();
    assert_eq!(doc.source(), "F (1) +G(2)");
    doc.update("F(\"😀\")".into()).unwrap();
    let splice = doc
        .root()
        .walk::<Call>()
        .next()
        .unwrap()
        .arguments()
        .splice(0, 0, &["1"])
        .unwrap();
    for (start, length) in [(2, 99), (4, 0), (2, 2)] {
        let raw = Edit::raw(TextSpan { start, length }, "x");
        assert_eq!(
            doc.apply_edits(&[splice.clone(), raw]),
            Err(DocumentError::InvalidRange)
        );
    }
    assert_eq!(doc.source(), "F(\"😀\")");
}

#[test]
fn direct_query_roles() {
    use dax_core::syntax::{Query as QueryView, RowConstructor, TableConstructor};
    let mixed = Document::parse(
        "DEFINE VAR x=1 WITH VISUAL SHAPE AXIS 0 GROUP [a] EVALUATE {x} garbage EVALUATE {2}"
            .into(),
        ParseOptions {
            source_kind: Query,
            ..Default::default()
        },
    )
    .unwrap();
    let query = mixed.root().walk::<QueryView>().next().unwrap();
    assert_eq!(
        query.statements().map(|n| n.text()).collect::<Vec<_>>(),
        ["EVALUATE {x}", "garbage", "EVALUATE {2}"]
    );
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
