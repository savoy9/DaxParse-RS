use dax_core::{BoundaryOwnership, TextEdit, TextSpan, apply_edits_in_span, parse};
use wasm_bindgen::prelude::*;

/// Show only the RETURN expression, marking uses of the first VAR, not shadows.
#[wasm_bindgen]
pub fn highlight(source: &str) -> Result<String, String> {
    let tree = parse(source, Default::default());
    if let Some(d) = tree.diagnostics().next() {
        return Err(format!("{}: {}", d.code.as_str(), d.code.default_message()));
    }
    let vars = tree
        .expression(tree.root().unwrap())
        .ok_or("Expected an expression")?;
    let first = tree.declarations(vars).next().ok_or("Expected VAR")?;
    let result = tree.return_expression(vars).ok_or("Expected RETURN")?;
    let edits: Vec<_> = tree
        .references(source)
        .filter(|r| r.declaration == Some(first))
        .map(|r| {
            let start = tree.trimmed_span(r.node).start;
            // A marker immediately after division would start a // comment.
            let replacement = if source[..start as usize].ends_with('/') {
                " /*use*/"
            } else {
                "/*use*/"
            };
            TextEdit {
                span: TextSpan { start, length: 0 },
                replacement,
            }
        })
        .collect();
    apply_edits_in_span(
        source,
        tree.trimmed_span(result),
        &edits,
        BoundaryOwnership::Start,
    )
    .map_err(|error| format!("Cannot highlight: {error:?}"))
}
