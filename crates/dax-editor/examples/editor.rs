use dax_core::{
    Document, Edit, TextSpan,
    syntax::{Call, Lambda, NodeView, Parentheses, RowConstructor, TableConstructor, TokenView},
};
use dax_editor::Editor;

fn structural(doc: &Document) -> (usize, usize) {
    let root = doc.root();
    let mut pairs = Vec::new();
    let mut folds = Vec::new();
    let mut delimiters = |open: TokenView, close: TokenView| {
        if open.is_missing() || close.is_missing() {
            return;
        }
        pairs.push((open.span(), close.span()));
        let inside = TextSpan {
            start: open.span().end(),
            length: close.span().start - open.span().end(),
        };
        if inside.text(doc.source()).contains(['\r', '\n']) {
            folds.push(inside)
        }
    };
    for n in root.walk::<Call>() {
        delimiters(n.open(), n.close())
    }
    for n in root.walk::<Parentheses>() {
        delimiters(n.open(), n.close())
    }
    for n in root.walk::<RowConstructor>() {
        delimiters(n.open(), n.close())
    }
    for n in root.walk::<TableConstructor>() {
        delimiters(n.open(), n.close())
    }
    for n in root.walk::<Lambda>() {
        delimiters(n.open(), n.close())
    }
    let mut highlights = Vec::new();
    for t in root.tokens() {
        for trivia in t.leading_trivia() {
            highlights.push((trivia.span(), format!("{:?}", trivia.kind())));
        }
        if t.span().length != 0 {
            highlights.push((t.span(), format!("{:?}", t.kind())))
        }
        for trivia in t.trailing_trivia() {
            highlights.push((trivia.span(), format!("{:?}", trivia.kind())));
        }
    }
    let token = doc.token_at(0).unwrap();
    let mut selection = vec![token.span()];
    selection.extend(
        std::iter::once(token.parent())
            .chain(token.parent().ancestors::<NodeView>())
            .map(|n| n.span())
            .filter(|s| s.length > 0),
    );
    selection.dedup();
    println!("{pairs:?} {folds:?} {selection:?} {highlights:?}");
    (pairs.len(), folds.len())
}

fn main() -> Result<(), dax_core::DocumentError> {
    let mut doc = Document::parse("F(1, ".into(), Default::default())?;
    let mut editor = Editor::new(&doc);
    let c = editor.cursor(&doc, 5)?;
    println!("{:?}", c.calls(&doc)?);
    println!("{:?}", c.expectations(&doc)?);
    doc.update("F(1, 2)".into())?;
    assert!(c.calls(&doc).is_err());
    assert!(editor.cursor(&doc, 7)?.calls(&doc)?.value.is_empty());
    doc.update("VAR x=1 RETURN F(x, ".into())?;
    let c = editor.cursor(&doc, 17)?;
    println!(
        "{:?} {:?}",
        editor.visible(&doc, &c)?,
        editor.definition(&doc, &c)?
    );
    doc.update("VAR x=1\r\nF(x)".into())?;
    println!(
        "{:?} {:?}",
        doc.diagnostics(),
        editor.explain(&doc, 0, true)?
    );
    if let dax_editor::Decision::Proposed(p) = editor.correction(&doc, 0)? {
        println!("{:?}", p.changes());
        p.apply(&mut doc)?;
    }
    let c = editor.cursor(&doc, 4)?;
    if let dax_editor::Decision::Proposed(p) = editor.rename(&doc, &c, "amount")? {
        println!("{:?}", p.changes());
        p.apply(&mut doc)?;
    }
    assert_eq!(doc.source(), "VAR amount=1\r\nRETURN F(amount)");

    // Both ranges refer to the same pre-edit buffer.
    doc.update("1 /*keep*/ + 2".into())?;
    doc.apply_edits(&[
        Edit::raw(
            TextSpan {
                start: 0,
                length: 1,
            },
            "10",
        ),
        Edit::raw(
            TextSpan {
                start: 13,
                length: 1,
            },
            "20",
        ),
    ])?;
    assert_eq!(doc.source(), "10 /*keep*/ + 20");
    for line in include_str!("../../../fixtures/editor-structure.tsv").lines() {
        let mut fields = line.split('\t');
        doc.update(fields.next().unwrap().replace("\\r\\n", "\r\n"))?;
        assert_eq!(
            structural(&doc),
            (
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap()
            )
        );
    }
    Ok(())
}
