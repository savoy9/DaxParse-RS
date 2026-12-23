use dax_core::{Document, DocumentError};
use dax_editor::Editor;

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
