use dax_core::{Document, ParseOptions, SourceKind};
use dax_editor::Editor;
use std::{hint::black_box, time::Instant};

fn main() {
    let options = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    for n in [4_000, 8_000] {
        let doc = Document::parse("EVALUATE {1 + }\n".repeat(n), options).unwrap();
        assert_eq!(doc.diagnostics().len(), n);
        let mut editor = Editor::new(&doc);
        let start = Instant::now();
        for i in 0..doc.diagnostics().len() {
            let e = editor.explain(&doc, i, true).unwrap();
            black_box((e.hint, e.grouped));
        }
        let full = start.elapsed();
        let start = Instant::now();
        for i in 0..doc.diagnostics().len() {
            let e = editor.explain_recovery(&doc, i, true).unwrap();
            black_box((e.hint, e.grouped));
        }
        let recovery = start.elapsed();
        println!("{n} diagnostics: explain {full:?}, explain_recovery {recovery:?}");
    }
}
