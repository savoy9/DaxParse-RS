use dax_analysis::{Analysis, Direction::*};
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
fn shared_metrics() {
    for line in include_str!("../../../fixtures/metrics.tsv").lines() {
        let [kind, source, expected] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let doc = document(source, kind);
        let m = Analysis::new(&doc).unwrap().metrics();
        assert_eq!(m.references as usize, doc.references().len());
        assert_eq!(
            [
                m.calls,
                m.max_call_depth,
                m.max_expression_depth,
                m.argument_slots,
                m.supplied,
                m.omitted,
                m.references,
                m.variables,
                m.max_scope_depth
            ]
            .map(|v| v.to_string())
            .join(" "),
            expected,
            "{source}"
        );
    }
}

#[test]
fn shared_graph_cases() {
    for line in include_str!("../../../fixtures/graph.tsv").lines() {
        let [kind, source, chain, reached, cyclic, edges] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let doc = document(source, kind);
        let a = Analysis::new(&doc).unwrap();
        let g = a.graph();
        assert_eq!(g.max_chain, chain.parse().ok(), "{source}");
        assert_eq!(
            [g.reachable.len(), g.cycles.len(), g.edges.len()],
            [reached, cyclic, edges].map(|v| v.parse().unwrap()),
            "{source}"
        );
        for e in &g.edges {
            for &i in &e.sites {
                let u = &a.occurrences()[i as usize];
                assert_eq!((u.owner, u.target), (e.owner, Some(e.target)));
            }
        }
    }
}

#[test]
fn families_exclude_cousins_and_retain_outer_captures() {
    use dax_core::syntax::Variable;
    let doc = document(
        "VAR a=1 VAR b=a+a+a VAR cousin=a VAR c=b RETURN F(c) + cousin",
        "Expression",
    );
    let a = Analysis::new(&doc).unwrap();
    let b = *doc.root().walk::<Variable>().nth(1).unwrap();
    let parents = a.traverse(b, Parents).unwrap();
    assert_eq!(parents.edges[0].sites, [0, 1, 2]);
    assert_eq!(a.traverse(b, Children).unwrap().edges.len(), 1);
    assert_eq!(a.traverse(b, Below).unwrap().edges.len(), 2);
    let full = a.traverse(b, Full).unwrap();
    assert_eq!(full.edges.len(), 3);
    assert!(!full.reachable.contains(&a.declarations()[2].id));
    let call = *doc.root().walk::<Call>().next().unwrap();
    assert_eq!(a.traverse(call, Above).unwrap().max_chain, Some(2));
    assert_eq!(
        a.traverse(doc.snapshot().root(), Full),
        Err(DocumentError::ForeignDocument)
    );
}

#[test]
fn deep_expression_selects_only_its_own_output_sites() {
    let source = format!(
        "DEFINE VAR a=1 EVALUATE {{F(a){}+a}} {}",
        "+1".repeat(5_000),
        "EVALUATE {a} ".repeat(5_000)
    );
    let doc = document(&source, "Query");
    let a = Analysis::new(&doc).unwrap();
    let call = *doc.root().walk::<Call>().next().unwrap();
    let family = a.traverse(call, Parents).unwrap();
    assert_eq!(family.edges.len(), 1);
    assert_eq!(family.edges[0].target, a.declarations()[0].id);
    assert_eq!(family.edges[0].sites, [1]);
}

#[test]
fn independent_query_outputs_and_uncalled_body() {
    use dax_core::syntax::{Evaluate, Lambda};
    let doc = document(
        "DEFINE VAR a=1 VAR b=a FUNCTION F=(x)=>x EVALUATE {a} EVALUATE {b}",
        "Query",
    );
    let a = Analysis::new(&doc).unwrap();
    let mut results = doc.root().walk::<Evaluate>();
    let direct = a.traverse(doc.root(), Parents).unwrap();
    assert_eq!(direct.edges.len(), 2);
    assert_eq!(direct.max_chain, Some(0));
    assert!(a.traverse(doc.root(), Children).unwrap().edges.is_empty());
    assert_eq!(
        a.traverse(*results.next().unwrap(), Above)
            .unwrap()
            .max_chain,
        Some(0)
    );
    assert_eq!(
        a.traverse(*results.next().unwrap(), Above)
            .unwrap()
            .max_chain,
        Some(1)
    );
    let lambda = *doc.root().walk::<Lambda>().next().unwrap();
    let parameter = a.declarations()[3].id;
    assert!(!a.graph().reachable.contains(&parameter));
    assert!(
        a.traverse(lambda, Above)
            .unwrap()
            .reachable
            .contains(&parameter)
    );
}

#[test]
fn simultaneous_duplicates_never_select_a_declaration() {
    use dax_core::syntax::ReferenceUse;
    let doc = document(
        "DEFINE VAR b=a VAR a=1 VAR A=2 EVALUATE {VAR a=a RETURN a}",
        "Query",
    );
    let a = Analysis::new(&doc).unwrap();
    let mut uses = doc.root().walk::<ReferenceUse>();
    let first = uses.next().unwrap();
    assert_eq!(first.reference_kind(), dax_core::ReferenceKind::Variable);
    assert!(first.declaration().is_none());
    assert_eq!(
        a.visible(
            *doc.root()
                .walk::<dax_core::syntax::Evaluate>()
                .next()
                .unwrap()
        )
        .unwrap(),
        [a.declarations()[0].id]
    );
    assert!(a.declarations()[3].shadowed.is_none());
    assert!(uses.next().unwrap().declaration().is_none());
    assert!(uses.next().unwrap().declaration().is_some());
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
        if source.contains('😀') {
            let column = &a.occurrences()[0];
            assert_eq!(column.span.start, 9);
            assert_eq!(column.span.text(source), "'O''Brien'[a]]b]");
            assert_eq!(column.name, "a]b");
        }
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
