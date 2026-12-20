use dax_wasm::{DaxDocument, apply_edits};

#[test]
fn packed_edits_are_transactional_and_rebuild_coordinates() {
    let mut doc = DaxDocument::new("\"😀\" + ".into(), 0, false, 256).unwrap();
    assert!(doc.diagnostics().contains("\"column\":7"));
    assert!(doc.apply_edits(&[2, 1, 1], "x").is_err());
    assert!(doc.apply_edits(&[0, 4, 1, 1, 2, 2], "xx").is_err());
    assert_eq!(doc.render(), "\"😀\" + ");
    doc.apply_edits(&[0, 4, 4, 7, 0, 5], "\"🎉\"1").unwrap();
    assert_eq!(doc.render(), "\"🎉\" + 1");
    assert_eq!(doc.diagnostics(), "[]");
    doc.update("1\n+".into());
    assert!(doc.diagnostics().contains("\"line\":2"));
    assert!(apply_edits("abc", &[0, 0], "").is_err());
    assert!(apply_edits("abc", &[0, 0, 1], "😀").is_err());
    assert!(apply_edits("abc", &[0, 0, 2, 1, 0, 1], "ab").is_err());
}
