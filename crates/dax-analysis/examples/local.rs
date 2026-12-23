use dax_analysis::{Analysis, Direction};
use dax_core::{
    Document, ParseOptions, SourceKind,
    syntax::{Call, Evaluate},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = "/* totals */ DEFINE VAR a=1 VAR b=a+a EVALUATE TOPN(3, {b}) EVALUATE {a}";
    let doc = Document::parse(
        source.into(),
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    )?;
    let first_token = doc.root().tokens().next().unwrap();
    assert_eq!(
        first_token.leading_trivia().next().unwrap().text(),
        "/* totals */"
    );
    let analysis = Analysis::new(&doc).map_err(|e| e.to_string())?;
    let top = doc.root().walk::<Call>().named("TOPN").next().unwrap();
    let first = doc.root().walk::<Evaluate>().next().unwrap();
    assert_eq!(analysis.visible(*top)?.len(), 2);
    assert_eq!(
        analysis.traverse(*first, Direction::Above)?.max_chain,
        Some(1)
    );
    let a = analysis.declarations()[0].id;
    let sites = analysis
        .occurrences()
        .iter()
        .filter(|u| u.target == Some(a))
        .count();
    assert_eq!(sites, 3);
    assert_eq!(analysis.metrics().calls, 1);
    Ok(())
}
