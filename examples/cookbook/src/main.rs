use dax_core::{
    Document, LineIndex, ParseArena, ParseOptions, ReducedReferences, ReferenceKind, Severity,
    SourceKind, TextEdit, apply_edits_and_parse_into, parse_into, syntax::Call, validate_into,
};

fn main() {
    let measure = ParseOptions {
        source_kind: SourceKind::Measure,
        ..Default::default()
    };
    let query = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    let mut arena = ParseArena::default();
    for (source, options, expected) in [
        ("SUM(T[X])", measure, true),
        ("EVALUATE T", measure, false),
        ("EVALUATE T", query, true),
        ("SUM(T[X])", query, false),
    ] {
        validate_into(source, options, &mut arena);
        let valid = !arena.diagnostics().any(|d| d.severity == Severity::Error);
        assert_eq!(valid, expected);
        println!("{:?}: {source} -> {valid}", options.source_kind);
    }

    let source = "SUM('Sales'[Amount]) + /* keep 🌍 */ [Tax]";
    let mut names = ReducedReferences::default();
    let uses = names.extract(source, measure, &mut arena);
    assert!(arena.diagnostics().next().is_none());
    assert_eq!(uses.len(), 3);
    for (reference, span) in uses {
        println!("{:?}: {}", reference.kind, span.text(source));
    }

    // Use a full tree for the call's arguments and a node-targeted edit.
    let root = parse_into(source, measure, &mut arena);
    let call = arena
        .descendant_nodes(root, false)
        .find(|&id| arena.callee(id).is_some())
        .unwrap();
    let argument = arena.arguments(call).next().unwrap();
    assert_eq!(arena.trimmed_span(argument).text(source), "'Sales'[Amount]");
    let tax = arena
        .references(source)
        .find(|r| r.kind == ReferenceKind::Measure && r.name == "Tax")
        .unwrap();
    let edit = TextEdit::node(&arena, tax.node, "[VAT]");
    let lines = LineIndex::new(source);
    let (start, length) = lines.mapper().span_to_utf16(edit.span).unwrap();
    assert_eq!(lines.mapper().utf16_to_byte(start), Some(edit.span.start));
    assert_eq!(
        lines.mapper().utf16_to_byte(start + length),
        Some(edit.span.end())
    );
    assert_eq!(lines.position(edit.span.start), Some((1, start + 1)));
    assert_eq!(start + 2, edit.span.start); // Globe: four bytes, two UTF-16 units.
    let mut output = String::new();
    let updated =
        apply_edits_and_parse_into(source, &[edit], measure, &mut arena, &mut output).unwrap();
    assert_eq!(output, "SUM('Sales'[Amount]) + /* keep 🌍 */ [VAT]");
    assert!(arena.diagnostics().next().is_none());
    assert_eq!(arena.to_full_string(updated, &output), output);
    println!("{output}");

    let mut doc = Document::parse("DIVIDE([Net], [Units], /* keep */ 0)".into(), measure).unwrap();
    let call = doc.root().walk::<Call>().named("DIVIDE").next().unwrap();
    let fallback = call.arguments().get(2).unwrap().expression().unwrap();
    doc.apply_edits(&[fallback.replace_with("BLANK()")])
        .unwrap();
    assert!(doc.is_valid());
    assert_eq!(doc.source(), "DIVIDE([Net], [Units], /* keep */ BLANK())");
}
