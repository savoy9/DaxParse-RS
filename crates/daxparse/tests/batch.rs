use arrow_array::{Array, RecordBatch, cast::AsArray, types::UInt64Type};
use arrow_ipc::reader::{FileReader, StreamReader};
use arrow_schema::DataType;
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::process::{Command, Output, Stdio};
use tempfile::tempdir;

fn run(args: &[&str], data: &[u8], status: i32) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_daxparse"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let out = std::thread::scope(|scope| {
        scope.spawn(move || input.write_all(data).unwrap());
        child.wait_with_output().unwrap()
    });
    assert_eq!(
        out.status.code(),
        Some(status),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn jsonl(data: &[u8]) -> Vec<Value> {
    serde_json::Deserializer::from_slice(data)
        .into_iter()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn projection_rejects_objects_in_scalar_columns() {
    for bad in [
        r#"{"dax":{"$serde_json::private::RawValue":"null"},"k":"Measure"}"#,
        r#"{"dax":"1","k":{"$serde_json::private::RawValue":"\"Query\""}}"#,
    ] {
        rejected_second_row(bad);
    }
}

#[test]
fn projection_validates_nested_names_even_in_ignored_columns() {
    rejected_second_row(r#"{"dax":"1","k":"Query","unused":{"a":[{"x":1,"\u0078":2}]}}"#);
    let data = br#"{"dax":"1","unused":[1e999,{"x":1},{"x":2}],"id":{"$serde_json::private::RawValue":"null","text":"},\"x\":2"}}"#;
    let out = run(&["--input-format", "jsonl", "--keep", "id"], data, 0);
    assert_eq!(
        jsonl(&out.stdout)[0]["id"],
        json!({"$serde_json::private::RawValue":"null", "text":"},\"x\":2"})
    );
}

fn rejected_second_row(bad: &str) {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("report");
    fs::write(&dest, "original").unwrap();
    let data = format!("{{\"dax\":null,\"k\":\"Measure\"}}\n{bad}\n");
    for format in ["jsonl", "arrow"] {
        let out = run(
            &[
                "--input-format",
                "jsonl",
                "--kind-column",
                "k",
                "--format",
                format,
                "--batch-size",
                "1",
                "--output",
                dest.to_str().unwrap(),
                "--overwrite",
            ],
            data.as_bytes(),
            3,
        );
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(
            err.contains("line 2") && err.contains("row_index 1"),
            "{err}"
        );
        assert_eq!(fs::read(&dest).unwrap(), b"original");
    }
}

const INPUT: &[u8] = br#"{"dax":null,"id":5}
{"dax":" // note","id":4}
{"dax":"[Tax] +","id":3}
{"dax":"[Tax] + 1","id":2}
"#;

#[test]
fn validation_and_extraction_status_do_not_lose_rows() {
    for command in [
        "check",
        "tokens",
        "tree",
        "refs",
        "analyze",
        "fingerprint",
        "template",
        "literals",
    ] {
        let mut args = vec![
            command,
            "--input-format",
            "jsonl",
            "--keep",
            "id",
            "--batch-size",
            "2",
            "--stats",
        ];
        let out = run(&args, INPUT, i32::from(command == "check"));
        let rows = jsonl(&out.stdout);
        assert_eq!(rows.len(), 4);
        for (i, state) in ["null", "empty", "invalid", "valid"].iter().enumerate() {
            assert_eq!(rows[i]["status"], *state);
            assert_eq!(rows[i]["row_index"], i);
            assert_eq!(rows[i]["id"], 5 - i);
            assert!(rows[i].get("source").is_none());
        }
        assert_eq!(rows[0]["valid"], Value::Null);
        assert!(!rows[2]["diagnostics"].as_array().unwrap().is_empty());
        if command == "analyze" {
            assert_eq!(rows[2]["refs"][0]["name"], "Tax");
            assert_eq!(rows[2].get("calls"), Some(&Value::Null));
            assert_eq!(rows[3]["calls"], 0);
        }
        let stats: Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(stats["rows"], 4);
        assert_eq!(stats["bytes"], INPUT.len());
        assert_eq!(stats["batch_size"], 2);
        for state in ["null", "empty", "invalid", "valid"] {
            assert_eq!(stats[state], 1);
        }
        for key in [
            "jobs",
            "elapsed_seconds",
            "rows_per_second",
            "bytes_per_second",
        ] {
            assert!(stats[key].as_f64().unwrap() > 0.);
        }
        args.push("--fail-on-invalid");
        assert_eq!(run(&args, INPUT, 1).stdout, out.stdout);
    }
    run(&["--input-format", "jsonl"], br#"{"dax":null}"#, 0);
    run(
        &[
            "analyze",
            "--input-format",
            "jsonl",
            "--select",
            "calls",
            "--kind",
            "UdfBody",
            "--deny-warnings",
        ],
        br#"{"dax":"(x: Mystery) => x"}"#,
        1,
    );
}

#[test]
fn usage_and_record_errors_are_distinct() {
    for args in [
        &["tokens", "--input-format", "arrow"][..],
        &["tree", "--input-format", "jsonl", "--format", "arrow-file"],
        &["--input-format", "arrow", "--offset-unit", "utf8"],
        &[
            "--input-format",
            "jsonl",
            "--format",
            "arrow",
            "--offset-unit",
            "utf8",
        ],
        &["--input-format", "jsonl", "--kind-column", "k", "--query"],
        &["--input-format", "jsonl", "--kind-column", "dax"],
        &["--input-format", "jsonl", "--keep", "k", "--keep-all"],
        &["--input-format", "jsonl", "--keep", "x,x"],
        &["--input-format", "jsonl", "--jobs", "0"],
        &["--input-format", "jsonl", "--batch-size", "0"],
        &["--input-format", "jsonl", "-e", "1"],
        &["--format", "arrow"],
        &["--input-format", "parquet"],
        &["--fail-on-invalid"],
    ] {
        assert!(run(args, b"", 2).stdout.is_empty());
    }
    for bad in [
        "",
        "[1]",
        "{",
        "null",
        "{}",
        r#"{"dax":false}"#,
        r#"{"dax":"1","dax":"2"}"#,
    ] {
        let data = format!("{{\"dax\":\"1\"}}\n{bad}\n{{\"dax\":\"3\"}}\n");
        let out = run(
            &["--input-format", "jsonl", "--batch-size", "1"],
            data.as_bytes(),
            3,
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("line 2"));
        assert_eq!(jsonl(&out.stdout).len(), 1);
    }
    for bad in [json!(null), json!(42), json!("unknown")] {
        let data = json!({"dax":null, "kind":bad});
        run(
            &["--input-format", "jsonl", "--kind-column", "kind"],
            data.to_string().as_bytes(),
            3,
        );
    }
    for number in [
        "-9223372036854775809",
        "18446744073709551616",
        "1e-500",
        "0.1234567890123456789",
    ] {
        let projection = format!("{{\"dax\":\"1\",\"id\":42,\"unused\":{number}}}");
        let out = run(
            &["--input-format", "jsonl", "--keep", "id"],
            projection.as_bytes(),
            0,
        );
        assert_eq!(jsonl(&out.stdout)[0]["id"], 42);
        let row = format!("{{\"dax\":\"1\",\"id\":{number}}}");
        run(
            &[
                "--input-format",
                "jsonl",
                "--keep",
                "id",
                "--format",
                "arrow",
            ],
            row.as_bytes(),
            3,
        );
    }
    let row = br#"{"dax":"\"1e-500\"","id":1.75e70}"#;
    let out = run(&["--input-format", "jsonl", "--keep", "id"], row, 0);
    assert_eq!(jsonl(&out.stdout)[0]["id"], 1.75e70);
    for format in ["jsonl", "arrow"] {
        let mut args = vec!["--input-format", "jsonl", "--format", format, "--keep-all"];
        let data = br#"{"dax":"1","status":"user","row_index":33}"#;
        run(&args, data, 3);
        args.extend(["--prefix", "result_"]);
        let out = run(&args, data, 0);
        if format == "jsonl" {
            let row = &jsonl(&out.stdout)[0];
            assert_eq!(row["result_row_index"], 0);
            assert_eq!(row["row_index"], 33);
            assert_eq!(row["result_status"], "valid");
        }
    }
}

#[test]
fn corrupt_middle_message_cannot_silently_drop_rows() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("result");
    fs::write(&dest, "original").unwrap();
    for format in ["arrow", "arrow-file"] {
        let mut data = run(
            &[
                "--input-format",
                "jsonl",
                "--keep",
                "dax",
                "--format",
                format,
                "--batch-size",
                "1",
            ],
            INPUT,
            1,
        )
        .stdout;
        // IPC file and stream use the same framed FlatBuffer messages.
        let mut pos = data.windows(4).position(|w| w == [0xff; 4]).unwrap();
        for i in 0..=2 {
            assert_eq!(&data[pos..pos + 4], &[0xff; 4]);
            let len = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
            pos += 8;
            let msg = arrow_ipc::root_as_message(&data[pos..pos + len]).unwrap();
            if i == 2 {
                assert_eq!(msg.header_type(), arrow_ipc::MessageHeader::RecordBatch);
                let tag = msg._tab.loc()
                    + msg._tab.vtable().get(arrow_ipc::Message::VT_HEADER_TYPE) as usize;
                data[pos + tag] = arrow_ipc::MessageHeader::NONE.0;
                break;
            }
            pos += len + msg.bodyLength() as usize;
        }
        let out = run(
            &[
                "--input-format",
                format,
                "--output",
                dest.to_str().unwrap(),
                "--overwrite",
            ],
            &data,
            3,
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("row_index 1"));
        assert_eq!(fs::read(&dest).unwrap(), b"original");
    }
}

#[test]
fn empty_partitions_and_nested_nulls_round_trip() {
    let args = [
        "--input-format",
        "jsonl",
        "--kind-column",
        "kind",
        "--keep",
        "dax,kind,meta",
        "--prefix",
        "a_",
        "--format",
        "arrow",
    ];
    let next = [
        "--input-format",
        "arrow",
        "--kind-column",
        "kind",
        "--keep",
        "meta",
    ];
    let empty = run(&args, b"", 0);
    assert!(run(&next, &empty.stdout, 0).stdout.is_empty());
    for meta in [Value::Null, json!([null]), json!({"key":null})] {
        let raw = json!({"kind":"Expression","dax":"1","meta":meta}).to_string();
        let data = run(&args, raw.as_bytes(), 0);
        let result = run(&next, &data.stdout, 0);
        assert_eq!(jsonl(&result.stdout)[0]["meta"], meta);
    }
}

#[test]
fn late_schema_and_ipc_errors_preserve_the_destination() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("result");
    let dest = path.to_str().unwrap();
    fs::write(&path, "original").unwrap();
    let args = [
        "--input-format",
        "jsonl",
        "--format",
        "arrow",
        "--batch-size",
        "1",
        "--keep-all",
        "--output",
        dest,
        "--overwrite",
    ];
    for bad in [
        r#"{"dax":"2","meta":{"id":"two"}}"#,
        r#"{"dax":"2","meta":{"id":2,"other":1}}"#,
        r#"{"dax":"2","meta":{"id":2},"extra":2}"#,
        r#"{"dax":"2"}"#,
        r#"{"dax":"2","meta":{"id":2.5}}"#,
    ] {
        let input = format!("{{\"dax\":\"1\",\"meta\":{{\"id\":1}}}}\n{bad}");
        let out = run(&args, input.as_bytes(), 3);
        assert!(String::from_utf8_lossy(&out.stderr).contains("line 2"));
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }
    let mut stream = run(&args[..7], INPUT, 1).stdout;
    stream.truncate(stream.len() - 2);
    let out = run(
        &["--input-format", "arrow", "--output", dest, "--overwrite"],
        &stream,
        3,
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("row_index 4"));
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    run(
        &["--input-format", "jsonl", "--output", dest, "--overwrite"],
        INPUT,
        1,
    );
    assert_eq!(jsonl(&fs::read(&path).unwrap()).len(), 4);
    fs::write(&path, INPUT).unwrap();
    let alias = dir.path().join("alias");
    fs::hard_link(&path, &alias).unwrap();
    run(
        &[
            "--input-format",
            "jsonl",
            dest,
            "--output",
            alias.to_str().unwrap(),
            "--overwrite",
        ],
        b"",
        3,
    );
    assert_eq!(fs::read(&path).unwrap(), INPUT);
}

#[test]
fn independent_transports_preserve_kinds_order_and_binary_products() {
    let input = "{\"expr\":\"EVALUATE {1}\",\"k\":\"Query\",\"ids\":[1,null]}\n{\"expr\":\"/*😀*/[Tax]\",\"k\":\"Expression\",\"ids\":[2]}\n";
    let stream = run(
        &[
            "analyze",
            "--input-format",
            "jsonl",
            "--column",
            "expr",
            "--kind-column",
            "k",
            "--keep-all",
            "--format",
            "arrow",
            "--select",
            "refs,l2",
            "--batch-size",
            "1",
        ],
        input.as_bytes(),
        0,
    )
    .stdout;
    let data = StreamReader::try_new(stream.as_slice(), None)
        .unwrap()
        .collect::<Result<Vec<RecordBatch>, _>>()
        .unwrap();
    assert_eq!(data.len(), 2);
    assert_eq!(
        data[1]
            .column_by_name("row_index")
            .unwrap()
            .as_primitive::<UInt64Type>()
            .value(0),
        1
    );
    let field = data[1].schema().field_with_name("l2").unwrap().clone();
    assert_eq!(field.data_type(), &DataType::FixedSizeBinary(16));
    assert_eq!(field.metadata()["dax.version"], "1");
    assert!(!field.metadata().contains_key("dax.source_kind"));
    assert!(data[0].column_by_name("diagnostics").is_none());
    assert_eq!(data[0].column_by_name("l2").unwrap().null_count(), 0);
    let file = run(
        &[
            "--input-format",
            "arrow",
            "--column",
            "expr",
            "--kind-column",
            "k",
            "--keep",
            "expr,k,ids",
            "--format",
            "arrow-file",
        ],
        &stream,
        0,
    )
    .stdout;
    assert_eq!(
        FileReader::try_new(Cursor::new(&file), None)
            .unwrap()
            .num_batches(),
        2
    );
    let out = run(
        &[
            "refs",
            "--input-format",
            "arrow-file",
            "--column",
            "expr",
            "--kind-column",
            "k",
            "--keep",
            "ids",
        ],
        &file,
        0,
    );
    let rows = jsonl(&out.stdout);
    assert_eq!(rows[0]["ids"], json!([1, null]));
    assert_eq!(rows[0]["sourceKind"], "Query");
    assert_eq!(rows[1]["refs"][0]["span"]["start"], 6);
    run(
        &["--input-format", "arrow-file"],
        &file[..file.len() - 4],
        3,
    );
    let empty = run(&["--input-format", "jsonl", "--format", "arrow"], b"", 0).stdout;
    assert_eq!(
        StreamReader::try_new(empty.as_slice(), None)
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn workers_produce_identical_bytes_across_batches() {
    for format in ["jsonl", "arrow", "arrow-file"] {
        let output = |jobs| {
            run(
                &[
                    "analyze",
                    "--input-format",
                    "jsonl",
                    "--format",
                    format,
                    "--jobs",
                    jobs,
                    "--batch-size",
                    "800",
                    "--select",
                    "diagnostics,refs,calls,l2,template",
                ],
                &INPUT.repeat(400),
                0,
            )
            .stdout
        };
        let serial = output("1");
        let parallel = output("3");
        assert!(serial == parallel, "nondeterministic {format} output");
    }
}
