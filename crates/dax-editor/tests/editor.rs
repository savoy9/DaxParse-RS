use dax_core::{Document, DocumentError};
use dax_editor::Editor;

#[test]
fn prefix_decisions() {
    use dax_core::{ParseOptions, SourceKind::*};
    for line in include_str!("../../../fixtures/editor-grammar.tsv").lines() {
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
            ..Default::default()
        };
        let d = Document::parse(f[1].replace('|', ""), options).unwrap();
        let mut editor = Editor::new(&d);
        for byte in (0..=d.source().len()).filter(|i| d.source().is_char_boundary(*i)) {
            let expected = editor
                .cursor(&d, byte as u32)
                .unwrap()
                .expectations(&d)
                .unwrap()
                .value;
            assert_eq!(
                expected.can_terminate,
                Document::parse(d.source()[..byte].to_owned(), options)
                    .unwrap()
                    .is_valid(),
                "{line} at {byte}"
            );
            if byte == f[1].find('|').unwrap() {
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
fn gaps() {
    let mut d = doc("");
    let mut editor = Editor::new(&d);
    for line in include_str!("../../../fixtures/editor-calls.tsv").lines() {
        let mut fields = line.split('\t');
        let marked = fields.next().unwrap().replace("\\r\\n", "\r\n");
        let byte = marked.find('|').unwrap() as u32;
        d.update(marked.replace('|', "")).unwrap();
        let c = editor.cursor(&d, byte).unwrap();
        let calls = c.calls(&d).unwrap();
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
            let cursor = editor.cursor(&d, pos as u32);
            assert_eq!(cursor.is_ok(), d.source().is_char_boundary(pos));
            if let Ok(c) = cursor {
                let [left, right] = c.neighbors(&d).unwrap();
                assert!(left.is_none_or(|t| t.span().start < pos as u32));
                assert!(right.is_none_or(|t| t.span().end() > pos as u32));
                c.calls(&d).unwrap();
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
        assert!(matches!(c.neighbors(&d), Err(DocumentError::StaleRevision)));
    }
}
