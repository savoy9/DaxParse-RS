use arrow_array::{Array, StringArray, StructArray, cast::AsArray};
use dax_arrow::{Operation, Selection};

fn main() -> Result<(), String> {
    let fields = Selection::new(["calls", "l2", "template"])?;
    let analyze = Operation::Analysis(Default::default(), fields);
    let chunks = [
        StringArray::from(vec![None, Some("// comment"), Some("SUM(")]),
        StringArray::from(vec!["SUM(Sales[Amount]) + 42"]),
    ];
    for chunk in &chunks {
        let report = StructArray::from(analyze.run(chunk)?);
        let status = report.column_by_name("status").unwrap().as_string::<i32>();
        let template = report
            .column_by_name("template")
            .unwrap()
            .as_string::<i32>();
        assert_eq!(report.len(), chunk.len());
        for (state, text) in status.iter().zip(template.iter()) {
            println!("{}: {text:?}", state.unwrap());
        }
    }
    Ok(())
}
