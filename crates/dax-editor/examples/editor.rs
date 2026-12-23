use dax_core::Document;
use dax_editor::Editor;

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
    Ok(())
}
