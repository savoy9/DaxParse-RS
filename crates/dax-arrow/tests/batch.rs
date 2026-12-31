use arrow_array::{
    Array, FixedSizeBinaryArray, Int32Array, LargeStringArray, ListArray, StringArray,
    StringViewArray, StructArray, cast::AsArray, types::Int64Type,
};
use arrow_schema::{DataType, Field};
use dax_arrow::{Operation, Selection};
use dax_core::{ParseOptions, SourceKind};
use serde_json::Value;

const PRODUCTS: [&str; 7] = [
    "calls",
    "l1",
    "l2",
    "l1_canonical",
    "l2_canonical",
    "literals",
    "template",
];

fn vectors() -> impl Iterator<Item = Value> {
    include_str!("../../../fixtures/fingerprint-v1.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn records(fields: &[(&str, DataType)]) -> DataType {
    let fields = fields
        .iter()
        .map(|(name, ty)| Field::new(*name, ty.clone(), true))
        .collect();
    DataType::new_list(DataType::Struct(fields), true)
}

// Same projection and input partitions as test_arrow_batch_contract in Python.
#[test]
fn shared_batch_contract() {
    use DataType::{Binary, FixedSizeBinary, Int64, Utf8};
    let cases: Vec<_> = vectors().collect();
    let source = |id: &str| cases.iter().find(|v| v["id"] == id).unwrap()["source"].as_str();
    let input = StringViewArray::from(vec![
        Some("skip"),
        source("null"),
        source("empty"),
        source("trivia"),
        Some("/*😀*/ F("),
        source("escaped"),
        source("string"),
    ]);
    let op = Operation::Analysis(Default::default(), Selection::new(PRODUCTS).unwrap());
    let diagnostics = records(&[
        ("code", Utf8),
        ("severity", Utf8),
        ("start", Int64),
        ("length", Int64),
    ]);
    let literals = records(&[
        ("slot", Int64),
        ("category", Utf8),
        ("spelling", Utf8),
        ("value", Utf8),
        ("start", Int64),
        ("length", Int64),
        ("role", Utf8),
        ("operator", Utf8),
        ("side", Utf8),
        ("call_start", Int64),
        ("call_length", Int64),
        ("argument", Int64),
    ]);
    let spans = records(&[("start", Int64), ("length", Int64)]);
    let expected = [
        ("status", Utf8, None),
        ("diagnostics", diagnostics, None),
        ("calls", Int64, None),
        ("l1", FixedSizeBinary(16), Some("1")),
        ("l2", FixedSizeBinary(16), Some("2")),
        ("l1_canonical", Binary, Some("1")),
        ("l2_canonical", Binary, Some("2")),
        ("literals", literals, Some("2")),
        ("template", Utf8, Some("2")),
        ("placeholders", spans, Some("2")),
        ("fingerprint_error", Utf8, None),
    ]
    .map(|(name, ty, level)| {
        let field = Field::new(name, ty, true);
        match level {
            Some(level) => field.with_metadata([
                ("dax.spec", "DAXFP"),
                ("dax.version", "1"),
                ("dax.level", level),
                ("dax.source_kind", "Expression"),
            ]),
            None => field,
        }
    });
    let data = op.run(&input.slice(1, 6)).unwrap();
    data.validate_full().unwrap();
    assert_eq!(
        data.data_type(),
        &DataType::Struct(Vec::from(expected).into())
    );
    let batch = StructArray::from(data);
    for (start, len) in [(0, 3), (3, 0), (3, 3)] {
        let part = StructArray::from(op.run(&input.slice(1 + start, len)).unwrap());
        assert_eq!(part, batch.slice(start, len));
    }
    let col = |name| batch.column_by_name(name).unwrap();
    assert_eq!(batch.null_count(), 0);
    assert_eq!(
        col("status").as_string::<i32>(),
        &StringArray::from(vec!["null", "empty", "empty", "invalid", "valid", "valid"])
    );
    for field in PRODUCTS.into_iter().chain(["placeholders"]) {
        assert_eq!(col(field).null_count(), 4);
        assert_eq!(col(field).slice(0, 4).null_count(), 4);
    }
    assert_eq!(col("fingerprint_error").null_count(), 6);
    let issues = col("diagnostics").as_list::<i32>();
    assert_eq!(issues.value_offsets(), &[0, 0, 0, 0, 2, 2, 2]);
    let details = issues.values().as_struct();
    assert_eq!(
        details.column(0).as_string::<i32>(),
        &StringArray::from(vec!["DAXP1001", "DAXP1002"])
    );
    assert_eq!(
        details.column(2).as_primitive::<Int64Type>().values(),
        &[9, 9]
    );
    let literals = col("literals").as_list::<i32>();
    assert_eq!(literals.value_length(4), 0);
    let literal = literals.value(5);
    assert_eq!(
        literal
            .as_struct()
            .column(5)
            .as_primitive::<Int64Type>()
            .value(0),
        12
    );
    assert_eq!(col("template").as_string::<i32>().value(5), "@p0");
    assert_eq!(col("placeholders").as_list::<i32>().value_length(4), 0);
    for field in PRODUCTS {
        let selected = Operation::Analysis(Default::default(), Selection::new([field]).unwrap());
        let result = StructArray::from(selected.run(&input.slice(1, 6)).unwrap());
        assert_eq!(result.column(2), col(field));
        let mut names = vec!["status", "diagnostics", field];
        if field == "template" {
            names.push("placeholders");
        }
        if field != "calls" {
            names.push("fingerprint_error");
        }
        assert_eq!(result.column_names(), names);
    }
}

#[test]
fn shared_fingerprint_goldens() {
    use SourceKind::*;
    let kinds = [
        Expression,
        Measure,
        CalculatedColumn,
        CalculatedTable,
        CalculationItem,
        FormatStringExpression,
        RowLevelSecurity,
        DetailRows,
        DataCoverage,
        UdfBody,
        Query,
        VisualCalculation,
        FormulaDefinition,
    ];
    for case in vectors().filter(|v| v["golden"].is_object()) {
        let source_kind = kinds
            .into_iter()
            .find(|k| format!("{k:?}") == case["kind"])
            .unwrap();
        let opts = ParseOptions {
            source_kind,
            ..Default::default()
        };
        let op = Operation::Analysis(opts, Selection::new(PRODUCTS).unwrap());
        let input = LargeStringArray::from(vec![case["source"].as_str()]);
        let row = StructArray::from(op.run(&input).unwrap());
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        for level in ["l1", "l2"] {
            let digest = row
                .column_by_name(level)
                .unwrap()
                .as_any()
                .downcast_ref::<FixedSizeBinaryArray>()
                .unwrap();
            let canonical = row
                .column_by_name(&format!("{level}_canonical"))
                .unwrap()
                .as_binary::<i32>();
            assert_eq!(case["golden"][level][0], hex(canonical.value(0)));
            assert_eq!(case["golden"][level][1], hex(digest.value(0)));
        }
    }
}

#[test]
fn masked_text_uses_syntax_not_token_kinds_or_slots() {
    let input = StringViewArray::from(vec![
        Some(r#"ROW("Display label", "sample", "Count", 42) // private note"#),
        Some(r#"TOPN(10,T,[A],(1),[B],0)"#),
        Some(r#"DATATABLE("N",1,2)"#),
        Some(r#"T.INV.2T(-1.25,+2E-3)+T.DIST.2T(42,@p0)"#),
        Some(r#"F('😀''//T'[A/*B*/], "a""//b", dt"2025-01-01", "a""//b")"#),
        Some("/*head*/VAR/*a*//*b*/x=[Sales]-/*gap*/-@p0\r\nRETURN x--tail"),
        Some(" [Unchanged] "),
        None,
        Some("/*only*/"),
        Some("\"secret\" + /*unfinished"),
    ]);
    let run = |fields: &[&str]| {
        let op = Operation::Analysis(
            Default::default(),
            Selection::new(fields.iter().copied()).unwrap(),
        );
        let data = op.run(&input).unwrap();
        data.validate_full().unwrap();
        StructArray::from(data)
    };
    let mask = run(&["masked_text"]);
    assert_eq!(
        mask.column_names(),
        ["status", "diagnostics", "masked_text", "fingerprint_error"]
    );
    assert_eq!(mask.column(3).null_count(), input.len());
    assert_eq!(
        mask.column(2).as_string::<i32>(),
        &StringArray::from(vec![
            Some("ROW(<string>, <string>, <string>, <number>) "),
            Some("TOPN(<number>,T,[A],(<number>),[B],<number>)"),
            Some("DATATABLE(<string>,<number>,<number>)"),
            Some("T.INV.2T(-<number>,+<number>)+T.DIST.2T(<number>,@p0)"),
            Some("F('😀''//T'[A/*B*/], <string>, <datetime>, <string>)"),
            Some("VAR x=[Sales]- -@p0\r\nRETURN x"),
            Some(" [Unchanged] "),
            None,
            None,
            None,
        ])
    );
    let mut fields = PRODUCTS.to_vec();
    fields.push("occurrences");
    let control = run(&fields);
    fields.insert(1, "masked_text");
    let combined = run(&fields);
    assert_eq!(combined.column(3), mask.column(2));
    for (name, column) in control.column_names().iter().zip(control.columns()) {
        assert_eq!(combined.column_by_name(name).unwrap(), column, "{name}");
    }
}

#[test]
fn rejects_bad_selections_and_non_strings_before_rows() {
    for fields in [
        vec![],
        vec!["unknown"],
        vec!["calls", "calls"],
        vec!["masked_text", "masked_text"],
        vec!["maskedText"],
        vec!["placeholders"],
        vec!["fingerprint_error"],
    ] {
        assert!(Selection::new(fields).is_err());
    }
    let op = Operation::Analysis(Default::default(), Selection::new(["calls"]).unwrap());
    assert!(op.run(&Int32Array::from(Vec::<i32>::new())).is_err());
}

#[test]
fn syntax_only_paths_retain_nulls_and_recovery() {
    let input = StringArray::from(vec![None, Some("42"), Some("/*😀*/ [x] +")]);
    let validation =
        StructArray::from(Operation::Validate(Default::default()).run(&input).unwrap());
    let refs = ListArray::from(
        Operation::References(Default::default())
            .run(&input)
            .unwrap(),
    );
    assert!(validation.is_null(0) && refs.is_null(0));
    assert!(validation.column(0).as_boolean().value(1));
    assert!(!validation.column(0).as_boolean().value(2));
    assert_eq!(refs.value_length(1), 0);
    let recovered = refs.value(2);
    let start = recovered.as_struct().column_by_name("start").unwrap();
    assert_eq!(start.as_primitive::<Int64Type>().value(0), 7);
}
