use dax_core::{Document, ParseOptions, SourceKind};
use dax_format::{FormatError, FormatOptions, format};
use serde_json::Value;

fn parse(row: &Value) -> Document {
    use SourceKind::*;
    let kind = row["source_kind"]
        .as_str()
        .or(row["kind"].as_str())
        .unwrap_or("Expression");
    let options = ParseOptions {
        source_kind: match kind {
            "Expression" => Expression,
            "Measure" => Measure,
            "CalculatedColumn" => CalculatedColumn,
            "CalculatedTable" => CalculatedTable,
            "CalculationItem" => CalculationItem,
            "FormatStringExpression" => FormatStringExpression,
            "RowLevelSecurity" => RowLevelSecurity,
            "DetailRows" => DetailRows,
            "DataCoverage" => DataCoverage,
            "UdfBody" => UdfBody,
            "Query" => Query,
            "VisualCalculation" => VisualCalculation,
            "FormulaDefinition" => FormulaDefinition,
            _ => panic!("unknown kind {kind}"),
        },
        allow_leading_equals: row["allow_leading_equals"].as_bool().unwrap_or(false),
        max_depth: row["max_depth"].as_i64().unwrap_or(256) as i32,
    };
    Document::parse(row["source"].as_str().unwrap().into(), options).unwrap()
}

fn check(row: &Value, doc: &Document, options: FormatOptions, known: &[&str]) -> Option<String> {
    let id = &row["id"];
    let result = format(doc, options, known);
    if !doc.is_valid() {
        assert_eq!(
            result,
            Err(FormatError::Syntax(doc.diagnostics().to_vec())),
            "{id}"
        );
        return None;
    }
    let output = result.unwrap_or_else(|e| panic!("{id} {options:?}: {e}"));
    let again = Document::parse(output.clone(), doc.options()).unwrap();
    assert!(again.is_valid(), "{id}");
    assert_eq!(
        format(&again, options, known).unwrap(),
        output,
        "{id} {options:?}"
    );
    Some(output)
}

fn combinations(row: &Value, doc: &Document, known: &[&str]) {
    for line_width in [24, 100] {
        for compact_parentheses in [true, false] {
            for leading_commas in [true, false] {
                check(
                    row,
                    doc,
                    FormatOptions {
                        line_width,
                        compact_parentheses,
                        leading_commas,
                    },
                    known,
                );
            }
        }
    }
}

#[test]
fn shared_goldens() {
    for line in include_str!("../../../fixtures/format.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = parse(&row);
        let known: Vec<_> = row["known_functions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect();
        let options = FormatOptions {
            line_width: row["line_width"].as_u64().unwrap_or(100) as usize,
            compact_parentheses: row["compact_parentheses"].as_bool().unwrap_or(false),
            leading_commas: row["leading_commas"].as_bool().unwrap_or(false),
        };
        let output = check(&row, &doc, options, &known);
        assert_eq!(output.as_deref(), row["expected"].as_str(), "{}", row["id"]);
        combinations(&row, &doc, &known);
    }
}

#[test]
fn two_t_calls_keep_the_callee_contiguous() {
    let known = ["T.INV.2T", "T.DIST.2T"];
    let row = serde_json::json!({"source":"t.inv.2t(t.Dist.2t(1,10),10)"});
    let doc = parse(&row);
    let formatted = check(&row, &doc, FormatOptions::default(), &known).unwrap();
    assert_eq!(formatted, "T.INV.2T ( T.DIST.2T ( 1, 10 ), 10 )");
    combinations(&row, &doc, &known);
}

#[test]
fn existing_corpora() {
    for file in ["cases", "stress", "bmp", "fingerprint-v1"] {
        let data = std::fs::read_to_string(format!("../../fixtures/{file}.jsonl")).unwrap();
        for line in data.lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            if !row["source"].is_null() {
                combinations(&row, &parse(&row), &["SUM", "IF", "CALCULATE"]);
            }
        }
    }
}

#[test]
fn comments_at_every_token_boundary() {
    let source = "VAR a=F(1,G(2,3),4) VAR b=a+2+3 RETURN ROW(\"x\",a,\"y\",b)";
    let original = Document::parse(source.into(), Default::default()).unwrap();
    for token in &original.arena().tokens {
        for note in [
            " /* inline */ ",
            " // trailing\n",
            "\n\n-- alone\n",
            " /* a */ -- b\n\n/* c */ ",
            "\n/* block */ ",
        ] {
            let mut text = source.to_string();
            text.insert_str(token.span.start as usize, note);
            let row = serde_json::json!({"id":text,"source":text});
            let doc = parse(&row);
            assert!(doc.is_valid());
            combinations(&row, &doc, &[]);
        }
    }
}
