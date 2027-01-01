use dax_core::{Document, DocumentError};
use dax_editor::Editor;

#[test]
fn packaged_example_matches_shared_fixtures() {
    assert_eq!(
        include_str!("../fixtures/editor-structure.tsv"),
        include_str!("../../../fixtures/editor-structure.tsv")
    );
    assert_eq!(
        include_str!("../fixtures/LICENSE"),
        include_str!("../../../fixtures/LICENSE")
    );
}

#[test]
fn prefix_decisions() {
    use dax_core::{ParseOptions, SourceKind::*};
    for line in include_str!("../../../fixtures/editor-grammar.tsv").lines() {
        let line = line.replace("\\r\\n", "\r\n");
        let f: Vec<_> = line.split('\t').collect();
        let source_kind = [
            Expression,
            Measure,
            CalculatedColumn,
            CalculatedTable,
            CalculationItem,
            FormatStringExpression,
            RowLevelSecurity,
            DetailRows,
            DataCoverage,
            VisualCalculation,
            FormulaDefinition,
            Query,
            UdfBody,
        ]
        .into_iter()
        .find(|k| format!("{k:?}") == f[0])
        .unwrap();
        let options = ParseOptions {
            source_kind,
            max_depth: f.get(5).map_or(256, |v| v.parse().unwrap()),
            allow_leading_equals: f.get(6) == Some(&"true"),
        };
        let d = Document::parse(f[1].replace('|', ""), options).unwrap();
        let mut editor = Editor::new(&d);
        for byte in (0..=d.source().len()).filter(|i| d.source().is_char_boundary(*i)) {
            let fact = editor
                .cursor(&d, byte as u32)
                .unwrap()
                .expectations(&d)
                .unwrap();
            let expected = fact.value;
            assert_eq!(
                expected.can_terminate,
                Document::parse(d.source()[..byte].to_owned(), options)
                    .unwrap()
                    .is_valid(),
                "{line} at {byte}"
            );
            if byte == f[1].find('|').unwrap() {
                if let Some(confidence) = f.get(7) {
                    assert_eq!(format!("{:?}", fact.confidence), *confidence, "{line}");
                }
                let choices: Vec<_> = expected
                    .items
                    .iter()
                    .map(|e| e.spelling.unwrap_or(e.role))
                    .collect();
                assert_eq!(expected.can_terminate, f[2] == "1", "{line}");
                for word in f[3].split_whitespace().filter(|w| *w != "-") {
                    assert!(choices.contains(&word), "{line}: {choices:?}");
                }
                assert!(!choices.contains(&f[4]), "{line}: {choices:?}");
            }
        }
    }
}

fn doc(source: &str) -> Document {
    Document::parse(source.into(), Default::default()).unwrap()
}

#[test]
fn call_prefixes_preserve_roles_and_distinguish_replacement_from_insertion() {
    for (source, at, expected) in [
        (
            "VAR.P()",
            4,
            &[("P", "DottedSegment"), ("S", "DottedSegment")][..],
        ),
        ("VAR.P()", 5, &[("(", "Punctuation")]),
        (
            "F(ASC BLANKS LAST)",
            13,
            &[
                ("FIRST", "ContextualKeyword"),
                ("LAST", "ContextualKeyword"),
            ],
        ),
    ] {
        let d = doc(source);
        let c = Editor::new(&d).cursor(&d, at).unwrap();
        let items = c.expectations(&d).unwrap().value.items;
        let actual: Vec<_> = items
            .iter()
            .map(|i| (i.spelling.unwrap(), i.role))
            .collect();
        assert_eq!(actual, expected, "{source} at {at}");
    }
}

#[test]
fn recovered_gaps_keep_scope_and_confidence() {
    use dax_editor::Confidence;
    let d = doc("VAR x=1 RETURN (VAR x=2 RETURN )");
    let mut e = Editor::new(&d);
    let c = e.cursor(&d, d.source().find(')').unwrap() as u32).unwrap();
    let visible = e.visible(&d, &c).unwrap();
    assert_eq!(visible.value.len(), 1);
    assert_eq!(visible.value[0].start, 20);
    let d = doc("VAR a=1 RETURN (VAR a=a");
    let mut e = Editor::new(&d);
    let c = e.cursor(&d, d.source().len() as u32).unwrap();
    let visible = e.visible(&d, &c).unwrap();
    assert_eq!(visible.value.len(), 1);
    assert_eq!(visible.value[0].start, 4);
    for (source, names) in [
        ("VAR x=1 VAR z=VAR x=2 RETURN x F(|x)", vec![4, 12]),
        ("VAR x=1 RETURN (VAR x=x|, 2)", vec![4]),
    ] {
        let d = doc(&source.replace('|', ""));
        let mut e = Editor::new(&d);
        let c = e.cursor(&d, source.find('|').unwrap() as u32).unwrap();
        let visible = e.visible(&d, &c).unwrap();
        assert_eq!(visible.confidence, Confidence::Partial);
        assert_eq!(
            visible.value.iter().map(|s| s.start).collect::<Vec<_>>(),
            names
        );
    }
    let d = doc("VAR 'x'=1 RETURN x");
    let mut e = Editor::new(&d);
    let c = e.cursor(&d, 17).unwrap();
    assert_eq!(e.visible(&d, &c).unwrap().confidence, Confidence::Partial);
    let d = Document::parse(
        "DEFINE FUNCTION [F]=()=>1 EVALUATE F()".into(),
        dax_core::ParseOptions {
            source_kind: dax_core::SourceKind::Query,
            ..Default::default()
        },
    )
    .unwrap();
    let mut e = Editor::new(&d);
    let c = e.cursor(&d, 0).unwrap();
    assert_eq!(e.visible(&d, &c).unwrap().confidence, Confidence::Partial);
    let d = doc("VAR x=1 F(x)");
    let c = Editor::new(&d).cursor(&d, 10).unwrap();
    assert_ne!(c.expectations(&d).unwrap().confidence, Confidence::Complete);
}

#[test]
fn rename_proof() {
    use dax_core::{ParseOptions, SourceKind};
    for line in include_str!("../../../fixtures/editor-rename.tsv").lines() {
        let f: Vec<_> = line.split('\t').collect();
        let source_kind = match f[0] {
            "Query" => SourceKind::Query,
            "UdfBody" => SourceKind::UdfBody,
            _ => SourceKind::Expression,
        };
        let mut d = Document::parse(
            f[1].replace('|', ""),
            ParseOptions {
                source_kind,
                ..Default::default()
            },
        )
        .unwrap();
        let mut e = Editor::new(&d);
        let c = e.cursor(&d, f[1].find('|').unwrap() as u32).unwrap();
        let decision = e.rename(&d, &c, f[2]).unwrap();
        assert_eq!(d.revision(), 0);
        match decision {
            dax_editor::Decision::Refused(r) => {
                assert_eq!(format!("!{:?}", r.reason), f[3], "{line}")
            }
            dax_editor::Decision::Proposed(p) => {
                assert_eq!(
                    p.apply(&mut d.snapshot()),
                    Err(DocumentError::ForeignDocument)
                );
                p.apply(&mut d).unwrap();
                assert_eq!(d.source(), f[3], "{line}");
                assert_eq!(p.apply(&mut d), Err(DocumentError::StaleRevision));
                assert!(matches!(
                    e.rename(&d, &c, f[2]),
                    Err(DocumentError::StaleRevision)
                ));
            }
        }
    }
}

#[test]
fn explicit_corrections() {
    use dax_core::{ParseOptions, SourceKind};
    for line in include_str!("../../../fixtures/editor-corrections.tsv").lines() {
        let f: Vec<_> = line
            .split('\t')
            .map(|s| s.replace("\\r\\n", "\r\n"))
            .collect();
        let source_kind = if f[0] == "Query" {
            SourceKind::Query
        } else {
            SourceKind::Expression
        };
        let mut d = Document::parse(
            f[1].clone(),
            ParseOptions {
                source_kind,
                ..Default::default()
            },
        )
        .unwrap();
        let mut e = Editor::new(&d);
        let decision = e.correction(&d, f[2].parse().unwrap()).unwrap();
        assert_eq!(d.revision(), 0);
        match decision {
            dax_editor::Decision::Refused(r) => assert_eq!(f[3], "-", "{line} {r:?}"),
            dax_editor::Decision::Proposed(p) => {
                assert_eq!(p.changes().len(), 1);
                assert_eq!(
                    p.apply(&mut d.snapshot()),
                    Err(DocumentError::ForeignDocument)
                );
                p.apply(&mut d).unwrap();
                assert_eq!(d.source(), f[3], "{line}");
                assert_eq!(p.apply(&mut d), Err(DocumentError::StaleRevision));
            }
        }
    }
}

#[test]
fn missing_parameter_opener_is_not_source_evidence() {
    let d = Document::parse(
        "x => 1".into(),
        dax_core::ParseOptions {
            source_kind: dax_core::SourceKind::UdfBody,
            ..Default::default()
        },
    )
    .unwrap();
    let detail = Editor::new(&d).explain(&d, 1, false).unwrap();
    assert_eq!(detail.related, None);
    assert!(detail.hint.contains("opening delimiter"));
}

fn compare_explanations(d: &Document) {
    let mut editor = Editor::new(d);
    for i in 0..d.diagnostics().len() {
        for group in [false, true] {
            let recovery = editor.explain_recovery(d, i, group).unwrap();
            let full = editor.explain(d, i, group).unwrap();
            assert_eq!(recovery.observed, full.observed);
            assert_eq!(recovery.related, full.related);
            assert_eq!(recovery.hint, full.hint);
            assert_eq!(recovery.grouped, full.grouped);
            let expected = editor
                .cursor(d, recovery.observed.start)
                .unwrap()
                .expectations(d)
                .unwrap();
            assert_eq!(full.expected.confidence, expected.confidence);
            assert_eq!(full.expected.value.items, expected.value.items);
            assert_eq!(
                full.expected.value.can_terminate,
                expected.value.can_terminate
            );
        }
    }
}

#[test]
fn recovery_evidence() {
    for line in include_str!("../../../fixtures/editor-explain.tsv").lines() {
        let f: Vec<_> = line.split('\t').collect();
        let source = f[0].replace("\\r\\n", "\r\n");
        let d = doc(&source);
        let mut e = Editor::new(&d);
        let original = d.diagnostics().to_vec();
        compare_explanations(&d);
        let index = f[1].parse().unwrap();
        let detail = e.explain(&d, index, true).unwrap();
        assert!(detail.hint.contains(f[2]), "{detail:?}");
        assert_eq!(
            detail
                .grouped
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(","),
            f[3].trim_matches('-')
        );
        assert!(e.explain(&d, index, false).unwrap().grouped.is_empty());
        assert_eq!(original, d.diagnostics());
        for (i, _) in source.char_indices() {
            let prefix = doc(&source[..i]);
            let mut editor = Editor::new(&prefix);
            for j in 0..prefix.diagnostics().len() {
                editor.explain(&prefix, j, true).unwrap();
            }
        }
    }
}

#[test]
fn independent_query_errors_stay_separate() {
    let d = Document::parse(
        "EVALUATE {1 + }\n".repeat(3),
        dax_core::ParseOptions {
            source_kind: dax_core::SourceKind::Query,
            ..Default::default()
        },
    )
    .unwrap();
    let original = d.diagnostics().to_vec();
    assert_eq!(original.len(), 3);
    compare_explanations(&d);
    let mut e = Editor::new(&d);
    for (i, diagnostic) in d.diagnostics().iter().enumerate() {
        let detail = e.explain_recovery(&d, i, true).unwrap();
        assert_eq!(detail.observed, diagnostic.span);
        assert!(detail.grouped.is_empty());
    }
    assert_eq!(original, d.diagnostics());
}

#[test]
fn explanations_check_owner_and_use_current_ordinals() {
    for group in [false, true] {
        let mut d = doc("F(G(1");
        let mut full = Editor::new(&d);
        let mut recovery = Editor::new(&d);
        let snapshot = d.snapshot();
        assert_eq!(
            full.explain(&snapshot, 0, group).unwrap_err(),
            DocumentError::ForeignDocument
        );
        assert_eq!(
            recovery.explain_recovery(&snapshot, 0, group).unwrap_err(),
            DocumentError::ForeignDocument
        );
        d.update("F(a b)".into()).unwrap();
        let current = d.diagnostics()[0].span;
        assert_eq!(full.explain(&d, 0, group).unwrap().observed, current);
        assert_eq!(
            recovery.explain_recovery(&d, 0, group).unwrap().observed,
            current
        );
        for i in [1, usize::MAX] {
            assert_eq!(
                full.explain(&d, i, group).unwrap_err(),
                DocumentError::InvalidRange
            );
            assert_eq!(
                recovery.explain_recovery(&d, i, group).unwrap_err(),
                DocumentError::InvalidRange
            );
        }
    }
}

#[test]
fn local_navigation() {
    use dax_core::{ParseOptions, SourceKind};
    for line in include_str!("../../../fixtures/editor-scope.tsv").lines() {
        let line = line.replace("\\r\\n", "\r\n");
        let f: Vec<_> = line.split('\t').collect();
        let source_kind = match f[0] {
            "Query" => SourceKind::Query,
            "UdfBody" => SourceKind::UdfBody,
            _ => SourceKind::Expression,
        };
        let d = Document::parse(
            f[1].replace('|', ""),
            ParseOptions {
                source_kind,
                ..Default::default()
            },
        )
        .unwrap();
        let mut e = Editor::new(&d);
        let c = e.cursor(&d, f[1].find('|').unwrap() as u32).unwrap();
        let visible = e.visible(&d, &c).unwrap();
        let names = visible
            .value
            .iter()
            .map(|s| s.text(d.source()))
            .collect::<Vec<_>>();
        assert_eq!(names.join(","), f[2].trim_matches('-'), "{line}");
        assert!(
            format!("{:?}", e.definition(&d, &c).unwrap().value).starts_with(f[3]),
            "{line}"
        );
        let sites = e.references(&d, &c).unwrap();
        assert_eq!(sites.value.len().to_string(), f[4], "{line}");
        assert_eq!(format!("{:?}", sites.confidence), f[5], "{line}");
        if let Ok(a) = dax_analysis::Analysis::new(&d) {
            for u in a.occurrences() {
                let c = e.cursor(&d, u.span.start).unwrap();
                if let Some(id) = u.target {
                    let dcl = a.declarations().iter().find(|d| d.id == id).unwrap();
                    assert_eq!(
                        e.definition(&d, &c).unwrap().value,
                        dax_editor::Definition::Local(dcl.span)
                    );
                }
            }
        }
    }
}

#[test]
fn gaps() {
    let mut expression = doc("");
    let mut query = Document::parse(
        String::new(),
        dax_core::ParseOptions {
            source_kind: dax_core::SourceKind::Query,
            ..Default::default()
        },
    )
    .unwrap();
    let mut expression_editor = Editor::new(&expression);
    let mut query_editor = Editor::new(&query);
    for line in include_str!("../../../fixtures/editor-calls.tsv").lines() {
        let (d, editor) = if line.ends_with("\tQuery") {
            (&mut query, &mut query_editor)
        } else {
            (&mut expression, &mut expression_editor)
        };
        let mut fields = line.split('\t');
        let marked = fields.next().unwrap().replace("\\r\\n", "\r\n");
        let byte = marked.find('|').unwrap() as u32;
        d.update(marked.replace('|', "")).unwrap();
        let c = editor.cursor(d, byte).unwrap();
        let calls = c.calls(d).unwrap();
        assert_eq!(
            format!("{:?}", calls.confidence),
            fields.next().unwrap(),
            "{line}"
        );
        let rows = calls
            .value
            .iter()
            .map(|call| {
                format!(
                    "{}:{}:{}",
                    call.callee.text(d.source()),
                    call.position,
                    call.slot.map_or("-".into(), |s| format!("{s:?}"))
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            if rows.is_empty() {
                "-".into()
            } else {
                rows.join(",")
            },
            fields.next().unwrap(),
            "{line}"
        );
        for pos in 0..=d.source().len() {
            let cursor = editor.cursor(d, pos as u32);
            assert_eq!(cursor.is_ok(), d.source().is_char_boundary(pos));
            if let Ok(c) = cursor {
                let [left, right] = c.neighbors(d).unwrap();
                let mut real = d
                    .arena()
                    .tokens
                    .iter()
                    .map(|t| t.span)
                    .filter(|s| s.length != 0);
                assert_eq!(
                    left.map(|t| t.span()),
                    real.clone().rfind(|s| s.start < pos as u32),
                    "{line} at {pos}"
                );
                assert_eq!(
                    right.map(|t| t.span()),
                    real.find(|s| s.end() > pos as u32),
                    "{line} at {pos}"
                );
                c.calls(d).unwrap();
            }
        }
        let other = d.snapshot();
        assert!(matches!(
            c.calls(&other),
            Err(DocumentError::ForeignDocument)
        ));
        assert!(matches!(
            editor.cursor(&other, 0),
            Err(DocumentError::ForeignDocument)
        ));
        d.update(d.source().into()).unwrap();
        assert!(matches!(c.neighbors(d), Err(DocumentError::StaleRevision)));
    }
}
