use dax_analysis::bindings::{Cache, FingerprintFields};
use dax_core::{Document, ParseArena, SourceKind};

// Compatibility check for the existing internal adapter, not a public API example.
fn canonical(tree: &ParseArena, text: &str, kind: SourceKind) -> Vec<u8> {
    FingerprintFields {
        l1_canonical: true,
        ..Default::default()
    }
    .read(&Cache::default(), tree, text, kind)
    .unwrap()
    .fingerprints
    .normalized
    .unwrap()
    .canonical
    .unwrap()
}

fn main() {
    let doc = Document::parse("1".into(), Default::default()).unwrap();
    let bytes = canonical(doc.arena(), doc.source(), doc.options().source_kind);
    assert_eq!(
        bytes,
        b"DAXFP\0\x01\x01\x11\x01\x01\0\0\0\x90\x01\0\0\0\x31"
    );
    assert_eq!(
        dax_analysis::Analysis::new(&doc).unwrap().metrics().calls,
        0
    );
    assert_eq!(
        dax_format::format(&doc, Default::default(), &[]).unwrap(),
        "1"
    );
    let mut editor = dax_editor::Editor::new(&doc);
    assert!(
        editor
            .cursor(&doc, 1)
            .unwrap()
            .calls(&doc)
            .unwrap()
            .value
            .is_empty()
    );
}
