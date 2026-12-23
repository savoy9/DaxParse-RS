use dax_analysis::Analysis;
use dax_core::{Document, DocumentError, ParseOptions, SourceKind, syntax::Call};

fn document(source: &str, kind: &str) -> Document {
    let source_kind = match kind {
        "Query" => SourceKind::Query,
        "UdfBody" => SourceKind::UdfBody,
        "Expression" => SourceKind::Expression,
        _ => panic!("{kind}"),
    };
    Document::parse(
        source.into(),
        ParseOptions {
            source_kind,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn shared_ownership_cases() {
    for line in include_str!("../../../fixtures/analysis.tsv").lines() {
        let [kind, source, expected] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let doc = document(source, kind);
        let a = Analysis::new(&doc).unwrap();
        let ids: Vec<_> = std::iter::once(a.outputs()[0].id)
            .chain(a.declarations().iter().map(|d| d.id))
            .collect();
        let index = |id| ids.iter().position(|x| *x == id).unwrap().to_string();
        let actual = a
            .occurrences()
            .iter()
            .map(|u| {
                let target = u
                    .target
                    .map(index)
                    .unwrap_or_else(|| if u.ambiguous { "?".into() } else { "-".into() });
                format!("{}:{target}", index(u.owner))
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(actual, expected, "{source}");
        let mut reduced = dax_core::ReducedReferences::default();
        let mut scratch = dax_core::ParseArena::default();
        assert!(
            reduced
                .extract(source, doc.options(), &mut scratch)
                .map(|(r, _)| r)
                .eq(doc.arena().references(source)),
            "{source}"
        );
    }
}

#[test]
fn destination_visibility_and_argument_slots() {
    let doc = document(
        "VAR x=1 RETURN TOPN(3, VAR x=x RETURN F(x), x)",
        "Expression",
    );
    let a = Analysis::new(&doc).unwrap();
    let [outer, inner] = a.declarations() else {
        panic!()
    };
    let mut calls = doc.root().walk::<Call>();
    assert_eq!(inner.shadowed, Some(outer.id));
    assert_eq!(a.visible(*calls.next().unwrap()).unwrap(), [outer.id]);
    assert_eq!(a.visible(*calls.next().unwrap()).unwrap(), [inner.id]);
    assert_eq!(
        a.visible(doc.snapshot().root()),
        Err(DocumentError::ForeignDocument)
    );
    assert_eq!(
        a.occurrences()
            .iter()
            .map(|u| u.argument)
            .collect::<Vec<_>>(),
        [None, Some(1), Some(1), Some(0), Some(2)]
    );
    let quoted = document("VAR 'Dispatch'=2 RETURN 2", "Expression");
    assert!(Analysis::new(&quoted).is_err());
}
