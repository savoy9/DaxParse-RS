use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::Write;
use std::process::{Command, Output, Stdio};
use tempfile::tempdir;

fn cli(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_daxparse"));
    command.args(args).env("NO_COLOR", "1");
    command
}

fn run(command: &mut Command, code: i32) -> Output {
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{command:?}: {output:?}");
    output
}

fn pipe(args: &[&str], data: &[u8], code: i32) -> Output {
    let mut child = cli(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(data).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    output
}

fn results(output: &Output) -> Vec<Value> {
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(data["schemaVersion"], 1);
    data["results"].as_array().unwrap().clone()
}

#[test]
fn check_rejects_empty_trivia_and_invalid_but_preserves_warning_severity() {
    let out = run(
        &mut cli(&["--json", "-e", "", "-e", " //x\r\n", "-e", "/*", "-e", "1"]),
        1,
    );
    assert!(out.stderr.is_empty());
    let rows = results(&out);
    assert_eq!(
        rows.iter().map(|r| &r["status"]).collect::<Vec<_>>(),
        ["empty", "empty", "invalid", "valid"]
    );
    assert!(
        rows.iter()
            .all(|r| r["command"] == "check" && r.get("source").is_none())
    );
    let args = [
        "check",
        "--kind",
        "UdfBody",
        "-e",
        "(x: mystery) => x",
        "--json",
    ];
    let normal = run(&mut cli(&args), 0);
    let denied = run(cli(&args).arg("--deny-warnings"), 1);
    assert_eq!(normal.stdout, denied.stdout);
    let row = &results(&normal)[0];
    assert_eq!(row["valid"], true);
    assert_eq!(row["diagnostics"][0]["severity"], "Warning");
    let quiet = run(&mut cli(&["--quiet", "-e", "1 +"]), 1);
    assert!(quiet.stdout.is_empty() && quiet.stderr.is_empty());
}

#[test]
fn explicit_kinds_help_and_usage() {
    let help = String::from_utf8(run(&mut cli(&["--help"]), 0).stdout).unwrap();
    for args in [
        vec!["check", "-e", "SUM(Sales[Amount])"],
        vec!["tokens", "--query", "-e", "EVALUATE Sales"],
        vec!["tree", "--full", "-e", "1 /*note*/ + 2"],
        vec!["refs", "--json", "-e", "VAR x = [A] RETURN x"],
        vec![
            "analyze",
            "--select",
            "metrics,dependencies,l2",
            "-e",
            "VAR x = 1 RETURN x",
        ],
        vec![
            "fingerprint",
            "--level",
            "l2",
            "--canonical",
            "--json",
            "-e",
            "1 + 2",
        ],
        vec!["literals", "-e", "ROW(\"Name\", 42)"],
        vec!["template", "-e", "ROW(\"Name\", @P0 + 42)"],
        vec!["context", "--at", "1:6", "-e", "F(1, "],
        vec!["explain", "-e", "F(1"],
        vec!["fix", "--diagnostic", "0", "-e", "F(1"],
        vec![
            "rename",
            "--offset",
            "4",
            "--to",
            "amount",
            "-e",
            "VAR x=1 RETURN x",
        ],
    ] {
        assert!(help.contains(&format!("daxparse {}", args[0])));
        run(&mut cli(&args), 0);
    }
    for kind in [
        "Expression",
        "Measure",
        "CalculatedColumn",
        "CalculatedTable",
        "CalculationItem",
        "FormatStringExpression",
        "RowLevelSecurity",
        "DetailRows",
        "DataCoverage",
        "UdfBody",
        "Query",
        "VisualCalculation",
        "FormulaDefinition",
    ] {
        let out = run(&mut cli(&["tree", "--kind", kind, "--json", "-e", "1"]), 0);
        assert_eq!(results(&out)[0]["sourceKind"], kind);
    }
    run(&mut cli(&["-e", "EVALUATE Sales"]), 1);
    run(&mut cli(&["--query", "-e", "EVALUATE Sales"]), 0);
    for args in [
        &["--kind", "bad"][..],
        &["--query", "--kind", "Measure"],
        &["--full"],
        &["--overwrite"],
        &["--quiet", "--json"],
        &["--offset-unit", "utf32"],
        &["--format", "bad"],
        &["analyze", "--select", "metrics,missing"],
        &["analyze", "--select", "refs,"],
        &["analyze", "--canonical"],
        &["fingerprint", "--select", "l2"],
        &["fingerprint", "--level", "l3"],
        &["literals", "--level", "l1"],
        &["-", "-"],
        &["--unknown"],
        &["-e"],
    ] {
        let out = run(&mut cli(args), 2);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
}

#[test]
fn recovered_context_tracks_scalar_boundaries_calls_and_local_bindings() {
    let source = "VAR x=1 /*😀*/\r\nRETURN F(x, ";
    let bytes: Vec<_> = format!("\u{feff}{source}")
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let context = |unit, flag, pos| {
        let out = pipe(
            &["context", "--json", "--offset-unit", unit, flag, pos],
            &bytes,
            0,
        );
        assert!(out.stderr.is_empty());
        let row = &results(&out)[0];
        assert_eq!(row["status"], "invalid");
        assert!(row.get("source").is_none());
        assert_eq!(row["diagnostics"][1]["index"], 1);
        row["context"].clone()
    };
    let c = context("utf16", "--at", "2:10");
    assert_eq!(c, context("utf16", "--offset", "25"));
    assert_eq!(c["definition"]["declaration"], json!({"start":4,"end":5}));
    assert_eq!(c["visible"]["spans"], json!([{"start":4,"end":5}]));
    assert_eq!(c["references"]["confidence"], "Partial");
    assert_eq!(c["references"]["spans"], json!([{"start":25,"end":26}]));
    let utf8 = context("utf8", "--offset", "27");
    assert_eq!(utf8, context("utf8", "--at", "2:10"));
    assert_eq!(utf8["neighbors"][1]["span"], json!({"start":27,"end":28}));
    let end = context("utf16", "--offset", "28");
    assert_eq!(end["calls"]["frames"][0]["position"], 1);
    assert!(
        end["expected"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["role"] == "Expression")
    );
    for (unit, flag, value) in [
        ("utf16", "--offset", "11"),
        ("utf8", "--offset", "11"),
        ("utf8", "--at", "1:12"),
        ("utf16", "--at", "0:1"),
        ("utf16", "--at", "1:30"),
        ("utf16", "--offset", "29"),
    ] {
        let out = pipe(&["context", "--offset-unit", unit, flag, value], &bytes, 2);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
}

#[test]
fn explanation_indices_select_one_verified_correction_not_a_bulk_repair() {
    let all = run(&mut cli(&["explain", "--json", "-e", "F(1,"]), 0);
    assert!(all.stderr.is_empty());
    let rows = &results(&all)[0]["explanations"];
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["suggestion"], Value::Null);
    assert_eq!(rows[1]["suggestion"], "Insert \")\" at utf16 4");
    assert_eq!(rows[1]["related"], json!({"start":1,"end":2}));
    let selected = run(
        &mut cli(&[
            "explain",
            "--diagnostic",
            "1",
            "--format",
            "jsonl",
            "-e",
            "F(1,",
        ]),
        0,
    );
    let row: Value = serde_json::from_slice(&selected.stdout).unwrap();
    assert_eq!(row["explanations"], json!([rows[1]]));
    assert_eq!(row["diagnostics"][1]["index"], 1);
    assert_eq!(
        results(&run(&mut cli(&["explain", "--json", "-e", "1"]), 0))[0]["explanations"],
        json!([])
    );
    let out = run(
        &mut cli(&["explain", "--diagnostic", "0", "-e", "VAR x=1 F(x)"]),
        0,
    );
    let report = String::from_utf8(out.stdout).unwrap();
    assert!(
        report.contains("diagnostic 0:")
            && report.contains("grouped: [1]")
            && report.contains("verified:")
    );
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("diagnostic 0, utf16")
    );
    let out = run(&mut cli(&["fix", "--diagnostic", "1", "-e", "F(1,"]), 0);
    assert_eq!(out.stdout, b"F(1,)");
    let out = pipe(
        &["fix", "--diagnostic", "0"],
        "VAR x=1 // 😀\r\n  F(x,\r\n".as_bytes(),
        0,
    );
    assert_eq!(out.stdout, "VAR x=1 // 😀\r\n  RETURN F(x,\r\n".as_bytes());
}

#[test]
fn rename_by_declaration_or_use_preserves_shadowing_comments_and_newlines() {
    let source = "/*😀*/VAR x=1\r\nRETURN (VAR x=x RETURN x)+'x'+\"x\" /*x*/\r\n";
    let expected = "/*😀*/VAR amount=1\r\nRETURN (VAR x=amount RETURN x)+'amount'+\"x\" /*x*/\r\n";
    for position in [["--at", "2:15"], ["--offset", "10"]] {
        let out = run(
            cli(&["rename", "--to", "amount", "-e", source]).args(position),
            0,
        );
        assert!(out.stderr.is_empty());
        assert_eq!(out.stdout, expected.as_bytes());
    }
    let out = run(
        &mut cli(&[
            "rename",
            "--kind",
            "UdfBody",
            "--offset",
            "6",
            "--to",
            "arg",
            "--json",
            "--include-source",
            "-e",
            "(x, y=x) => x+y",
        ]),
        0,
    );
    let row = &results(&out)[0];
    assert_eq!(row["rewritten"], "(arg, y=arg) => arg+y");
    assert_eq!(row["source"], "(x, y=x) => x+y");
    assert!(row.get("refusal").is_none());
}

#[test]
fn refusals_never_print_a_rewrite_or_install_output() {
    for (args, reason) in [
        (
            &["fix", "--diagnostic", "0", "-e", "F(-1"][..],
            "AmbiguousPlacement",
        ),
        (
            &[
                "rename",
                "--to",
                "y",
                "--offset",
                "4",
                "-e",
                "VAR x=1 RETURN (VAR y=2 RETURN x+y)",
            ],
            "Capture",
        ),
        (
            &[
                "rename",
                "--to",
                "z",
                "--offset",
                "4",
                "-e",
                "VAR x=1 RETURN x+",
            ],
            "InvalidDocument",
        ),
        (
            &["rename", "--to", "z", "--offset", "0", "-e", "[Sales]"],
            "NotLocal",
        ),
        (
            &[
                "rename",
                "--to",
                "RETURN",
                "--offset",
                "4",
                "-e",
                "VAR x=1 RETURN x",
            ],
            "InvalidIdentifier",
        ),
    ] {
        let blocked = run(&mut cli(args), 4);
        assert!(blocked.stdout.is_empty());
        assert!(String::from_utf8(blocked.stderr).unwrap().contains(reason));
        let out = run(cli(args).arg("--json"), 4);
        assert!(out.stderr.is_empty());
        let row = &results(&out)[0];
        assert_eq!(row["refusal"]["reason"], reason);
        assert_eq!(row.get("rewritten"), Some(&Value::Null));
        assert!(row.get("source").is_none());
    }
    let dir = tempdir().unwrap();
    let source = dir.path().join("original.dax");
    let alias = dir.path().join("alias.dax");
    let dest = dir.path().join("result.txt");
    fs::write(&source, "F(1").unwrap();
    fs::hard_link(&source, &alias).unwrap();
    let fix = ["fix", "--diagnostic", "0", "--overwrite", "--output"];
    for path in [&source, &alias] {
        run(cli(&fix).arg(path).arg(&source), 3);
        assert_eq!(fs::read(path).unwrap(), b"F(1");
    }
    run(cli(&fix).arg(&dest).arg(&source).arg(&alias), 0);
    assert_eq!(fs::read(&dest).unwrap(), b"F(1)");
    fs::write(dir.path().join("another.dax"), "F(2").unwrap();
    let multi = run(cli(&fix).current_dir(dir.path()).arg(&dest).arg("*.dax"), 2);
    assert!(multi.stdout.is_empty());
    run(cli(&fix).arg(&dest).args(["-e", "F(-1"]), 4);
    run(
        cli(&fix)
            .arg(&dest)
            .arg(&source)
            .arg(dir.path().join("missing")),
        3,
    );
    assert_eq!(fs::read(&dest).unwrap(), b"F(1)");
    assert_eq!(fs::read(&source).unwrap(), b"F(1");
}

#[test]
fn multiple_documents_do_not_mask_input_failures_in_either_order() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("bad.dax"), [0xff]).unwrap();
    for args in [
        [
            "-e",
            "F(1",
            "-e",
            "F(2",
            "-e",
            "F(3",
            "missing.dax",
            "bad.dax",
        ],
        [
            "bad.dax",
            "missing.dax",
            "-e",
            "F(1",
            "-e",
            "F(2",
            "-e",
            "F(3",
        ],
    ] {
        let out = run(
            cli(&["fix", "--diagnostic", "0"])
                .current_dir(dir.path())
                .args(args),
            3,
        );
        assert!(out.stdout.is_empty());
        let errors = String::from_utf8(out.stderr).unwrap();
        assert_eq!(errors.matches("expected exactly one document").count(), 1);
        assert!(errors.contains("missing.dax") && errors.contains("bad.dax: invalid UTF-8"));
    }
}

#[test]
fn editor_commands_reject_invalid_options_and_multiple_documents() {
    for args in [
        &["context"][..],
        &["context", "--at", "1:1", "--offset", "0"],
        &["context", "--at", "1:1:1"],
        &["context", "--offset", "0", "--diagnostic", "0"],
        &["rename", "--offset", "0"],
        &["rename", "--to", "x"],
        &["fix"],
        &["fix", "--diagnostic", "99"],
        &["fix", "--diagnostic", "0", "--to", "x"],
        &["explain", "--diagnostic", "2"],
        &["explain", "--offset", "0"],
        &["check", "--at", "1:1"],
        &["refs", "--to", "x"],
        &["fix", "--diagnostic", "0", "-e", "F(1"],
    ] {
        let out = run(cli(args).args(["-e", "F(1"]), 2);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
    for args in [
        &["context", "--offset", "0"][..],
        &["explain"],
        &["fix", "--diagnostic", "0"],
        &["rename", "--offset", "0", "--to", "x"],
    ] {
        run(cli(args).args(["--input-format", "jsonl", "-"]), 2);
    }
}

#[test]
fn analysis_defaults_match_shared_metrics_and_refs() {
    for line in include_str!("../../../fixtures/metrics.tsv").lines() {
        let [kind, source, expected] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let out = run(
            &mut cli(&["analyze", "--json", "--kind", kind, "-e", source]),
            0,
        );
        let row = &results(&out)[0];
        let metrics = [
            "calls",
            "max_call_depth",
            "max_expression_depth",
            "argument_slots",
            "supplied",
            "omitted",
            "references",
            "variables",
            "max_scope_depth",
        ];
        assert_eq!(
            metrics.map(|name| row[name].to_string()).join(" "),
            expected,
            "{source}"
        );
        assert_eq!(
            row["refs"].as_array().unwrap().len() as u64,
            row["references"]
        );
        assert_eq!(row["diagnostics"], json!([]));
        for field in [
            "outputs",
            "edges",
            "fingerprintVersion",
            "l1",
            "literals",
            "template",
            "source",
        ] {
            assert!(row.get(field).is_none(), "{field}");
        }
    }
}

#[test]
fn dependency_selection_retains_document_local_joins_and_cycles() {
    for line in include_str!("../../../fixtures/graph.tsv").lines() {
        let [kind, source, chain, reached, cyclic, edges] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let out = run(
            &mut cli(&[
                "analyze",
                "--json",
                "--kind",
                kind,
                "--select",
                "dependencies",
                "-e",
                source,
            ]),
            0,
        );
        let row = &results(&out)[0];
        assert_eq!(row["max_chain"], json!(chain.parse::<u32>().ok()));
        for (name, count) in [("reachable", reached), ("cycles", cyclic), ("edges", edges)] {
            assert_eq!(
                row[name].as_array().unwrap().len(),
                count.parse::<usize>().unwrap()
            );
        }
        for edge in row["edges"].as_array().unwrap() {
            for site in edge["sites"].as_array().unwrap() {
                let occurrence = &row["occurrences"][site.as_u64().unwrap() as usize];
                assert_eq!(occurrence["owner"], edge["owner"]);
                assert_eq!(occurrence["target"], edge["target"]);
            }
        }
        assert!(row.get("refs").is_none() && row.get("calls").is_none());
    }
}

#[test]
fn selection_is_deterministic_and_does_not_publish_prerequisites() {
    let args = [
        "analyze",
        "--format",
        "jsonl",
        "-e",
        "VAR a=1 RETURN a",
        "-e",
        "F(1)",
    ];
    let out = run(
        cli(&args).args(["--select", "calls,edges,l2_canonical", "--select", "calls"]),
        0,
    );
    assert!(out.stderr.is_empty());
    assert_eq!(
        out.stdout,
        run(cli(&args).args(["--select", "l2_canonical,calls,edges"]), 0).stdout
    );
    let wire = String::from_utf8(out.stdout).unwrap();
    assert_eq!(wire.lines().count(), 2);
    for (i, line) in wire.lines().enumerate() {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["schemaVersion"], 1);
        assert_eq!(row["calls"], i);
        assert!(row["edges"].is_array() && row["l2_canonical"].is_string());
        for field in [
            "diagnostics",
            "refs",
            "variables",
            "declarations",
            "occurrences",
            "cycles",
            "l1",
            "l2",
            "l1_canonical",
            "literals",
            "template",
            "source",
        ] {
            assert!(row.get(field).is_none(), "{field}");
        }
    }
    let help = String::from_utf8(run(&mut cli(&["analyze", "--help"]), 0).stdout).unwrap();
    for field in [
        "dependencies",
        "edges",
        "max_chain",
        "l2_canonical",
        "max_scope_depth",
    ] {
        assert!(help.contains(field));
    }
}

#[test]
fn both_digests_and_canonical_bytes_match_shared_goldens() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    for line in include_str!("../../../fixtures/fingerprint-v1.jsonl").lines() {
        let vector: Value = serde_json::from_str(line).unwrap();
        let Some(golden) = vector.get("golden") else {
            continue;
        };
        let args = [
            "fingerprint",
            "--json",
            "--kind",
            vector["kind"].as_str().unwrap(),
            "-e",
            vector["source"].as_str().unwrap(),
        ];
        let plain = &results(&run(&mut cli(&args), 0))[0];
        let full = &results(&run(cli(&args).arg("--canonical"), 0))[0];
        assert_eq!(plain["fingerprintVersion"], 1);
        assert!(plain.get("literals").is_none() && plain.get("template").is_none());
        for level in ["l1", "l2"] {
            assert_eq!(plain[level], golden[level][1], "{}", vector["id"]);
            assert_eq!(full[level], plain[level]);
            let key = format!("{level}_canonical");
            assert!(plain.get(&key).is_none());
            let bytes = STANDARD.decode(full[&key].as_str().unwrap()).unwrap();
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(hex, golden[level][0]);
        }
    }
    let one = run(
        &mut cli(&[
            "fingerprint",
            "--json",
            "--level",
            "l2",
            "--canonical",
            "-e",
            "1",
        ]),
        0,
    );
    let row = &results(&one)[0];
    assert!(row.get("l1").is_none() && row.get("l1_canonical").is_none());
    assert!(row["l2"].is_string() && row["l2_canonical"].is_string());
}

#[test]
fn protected_literals_and_placeholder_ranges_use_distinct_unicode_buffers() {
    let source = "/*😀 @p1*/ ROW(\"名\", @P0 + -42, \"B\", \"🎈\")\r\n";
    let template = "/*😀 @p1*/ ROW(\"名\", @P0 + -@p1, \"B\", @p2)\r\n";
    for unit in ["utf16", "utf8"] {
        let count = |s: &str| {
            if unit == "utf16" {
                s.encode_utf16().count()
            } else {
                s.len()
            }
        };
        let span = |s: &str, text: &str| {
            let start = count(&s[..s.rfind(text).unwrap()]);
            json!({"start": start, "end": start + count(text)})
        };
        let args = ["--offset-unit", unit, "--json", "-e", source];
        let inventory = &results(&run(cli(&["literals"]).args(args), 0))[0];
        let rows = &inventory["literals"];
        assert_eq!(rows.as_array().unwrap().len(), 4);
        assert_eq!(rows[0]["role"], "OutputName");
        assert_eq!(rows[0]["slot"], Value::Null);
        assert_eq!(rows[1]["slot"], 0);
        assert_eq!(rows[1]["operator"], "MinusToken");
        assert_eq!(rows[1]["side"], "Unary");
        assert_eq!(rows[1]["call"], span(source, "ROW"));
        assert_eq!(rows[1]["argument"], 1);
        assert_eq!(rows[2]["role"], "OutputName");
        assert_eq!(rows[3]["slot"], 1);
        assert_eq!(rows[3]["value"], "🎈");
        assert_eq!(rows[3]["span"], span(source, "\"🎈\""));
        assert!(inventory.get("l1").is_none() && inventory.get("template").is_none());
        let rendered = &results(&run(cli(&["template"]).args(args), 0))[0];
        assert_eq!(rendered["template"], template);
        assert_eq!(
            rendered["placeholders"],
            json!([span(template, "@p1"), span(template, "@p2")])
        );
        assert!(rendered.get("literals").is_none() && rendered.get("l2").is_none());
    }
}

#[test]
fn recovery_blocks_only_strict_products_and_never_emits_partial_keys() {
    let args = [
        "analyze",
        "--json",
        "-e",
        "[Sales] +",
        "-e",
        "/* trivia */",
        "-e",
        "[X]",
    ];
    let recovered = results(&run(cli(&args).args(["--select", "diagnostics,refs"]), 0));
    assert_eq!(recovered[0]["refs"][0]["name"], "Sales");
    assert_eq!(recovered[1]["status"], "empty");
    let out = run(
        cli(&args).args([
            "--select",
            "refs,diagnostics,calls,edges,fingerprint,literals,template",
        ]),
        1,
    );
    assert!(out.stderr.is_empty());
    let rows = results(&out);
    for i in 0..2 {
        assert_eq!(rows[i]["diagnostics"], recovered[i]["diagnostics"]);
        assert_eq!(rows[i]["refs"], recovered[i]["refs"]);
        for field in [
            "calls",
            "edges",
            "l1",
            "l2",
            "literals",
            "template",
            "placeholders",
        ] {
            assert_eq!(rows[i].get(field), Some(&Value::Null), "{field}");
        }
    }
    assert_eq!(rows[2]["literals"], json!([]));
    assert_eq!(rows[2]["placeholders"], json!([]));
    assert_eq!(rows[2]["template"], "[X]");
    assert!(rows[2]["l1"].is_string());
    let out = run(
        &mut cli(&[
            "fingerprint",
            "--query",
            "--canonical",
            "--json",
            "-e",
            "EVALUATE {1} EVALUATE {",
        ]),
        1,
    );
    let row = &results(&out)[0];
    for field in ["l1", "l2", "l1_canonical", "l2_canonical"] {
        assert_eq!(row.get(field), Some(&Value::Null));
    }
    let limit = "(".repeat(1024);
    let out = pipe(&["fingerprint", "--json"], limit.as_bytes(), 1);
    assert_eq!(results(&out)[0]["fingerprintError"], "LimitExceeded");
}

#[test]
fn strict_decoding_on_files_and_pipes_excludes_bom_from_coordinates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input.dax");
    let source = "/*😀*/\r\nF(😀)";
    let mut encodings = vec![
        source.as_bytes().to_vec(),
        format!("\u{feff}{source}").into_bytes(),
    ];
    for encode in [u16::to_le_bytes, u16::to_be_bytes] {
        encodings.push(
            format!("\u{feff}{source}")
                .encode_utf16()
                .flat_map(encode)
                .collect(),
        );
    }
    for bytes in encodings {
        fs::write(&path, &bytes).unwrap();
        let args = ["--json", "--include-source"];
        for out in [pipe(&args, &bytes, 1), run(cli(&args).arg(&path), 1)] {
            assert!(out.stderr.is_empty());
            let row = &results(&out)[0];
            assert_eq!(row["source"], source);
            assert_eq!(row["offsetUnit"], "utf16");
            let d = &row["diagnostics"][0];
            assert_eq!(d["span"], json!({"start":10,"end":12}));
            assert_eq!(
                (&d["line"], &d["column"], &d["endColumn"]),
                (&json!(2), &json!(3), &json!(5))
            );
        }
        let out = pipe(&["--offset-unit", "utf8", "--json", "-"], &bytes, 1);
        let row = &results(&out)[0];
        assert_eq!(row["offsetUnit"], "utf8");
        assert_eq!(row["diagnostics"][0]["span"], json!({"start":12,"end":16}));
        assert_eq!(row["diagnostics"][0]["endColumn"], 5);
    }
    let human = pipe(&[], source.as_bytes(), 1);
    let errors = String::from_utf8(human.stderr).unwrap();
    assert!(errors.contains("<stdin>:2:3: Error DAXL1001:") && errors.contains("utf16 [10, 12)"));
    assert!(!errors.contains('\x1b'));
    assert!(
        !String::from_utf8(human.stdout)
            .unwrap()
            .contains("DAXL1001")
    );
    for bad in [
        &[0xff][..],
        &[0xff, 0xfe, 0],
        &[0xfe, 0xff, 0xd8, 0],
        &[0xff, 0xfe, 0, 0xdc],
    ] {
        assert!(!pipe(&[], bad, 3).stderr.is_empty());
        fs::write(&path, bad).unwrap();
        let out = run(cli(&["--json"]).arg(&path).args(["-e", "1"]), 3);
        assert_eq!(results(&out).len(), 1);
        assert!(!out.stderr.is_empty());
    }
}

#[test]
fn globs_recursion_stdin_and_file_identity_preserve_first_occurrences() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("sub")).unwrap();
    for (file, text) in [
        ("z.dax", "9"),
        ("a.dax", "1"),
        ("b.dax", "2"),
        ("ignored.dax", "8"),
        ("other.txt", "7"),
    ] {
        fs::write(root.join(file), text).unwrap();
    }
    fs::write(root.join("sub").join("c.dax"), "3").unwrap();
    fs::write(root.join(".gitignore"), "ignored.dax\n").unwrap();
    fs::hard_link(root.join("a.dax"), root.join("alias.dax")).unwrap();
    let out = run(
        cli(&[
            "--json",
            "--include-source",
            "z.dax",
            "-e",
            "4",
            "[ab]*.dax",
            "-",
            "a.dax",
            "--recursive",
            ".",
        ])
        .current_dir(root)
        .stdin(File::open(root.join("other.txt")).unwrap()),
        0,
    );
    let rows = results(&out);
    assert_eq!(
        rows.iter().map(|r| &r["source"]).collect::<Vec<_>>(),
        ["9", "4", "1", "2", "7", "3"]
    );
    assert_eq!(rows[2]["input"], "a.dax");
    assert_eq!(rows[4]["input"], "<stdin>");
    let out = run(
        cli(&["--json", "missing*.dax", "-e", "1 +", "*.dax"]).current_dir(root),
        3,
    );
    assert!(
        String::from_utf8(out.stderr.clone())
            .unwrap()
            .contains("no matching files")
    );
    assert_eq!(results(&out).len(), 5);
    run(cli(&["."]).current_dir(root), 3);
    run(cli(&["1 + 1"]).current_dir(root), 3);
    run(cli(&["--", "-/*.dax"]).current_dir(root), 3);
    fs::create_dir(root.join("-")).unwrap();
    fs::write(root.join("-").join("file.dax"), "1").unwrap();
    run(cli(&["--", "-/*.dax"]).current_dir(root), 0);
}

#[test]
fn malformed_globs_do_not_mask_independent_results_or_higher_exit_codes() {
    let dir = tempdir().unwrap();
    let args = ["--json", "-e", "1 +", "[a", "-e", "1"];
    let out = run(cli(&args).current_dir(dir.path()), 2);
    let rows = results(&out);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["status"], "invalid");
    assert_eq!(rows[1]["status"], "valid");
    let out = run(cli(&["missing.dax"]).args(args).current_dir(dir.path()), 3);
    assert_eq!(results(&out), rows);
    let errors = String::from_utf8(out.stderr).unwrap();
    assert!(errors.contains("missing.dax") && errors.contains("[a"));
    let report = dir.path().join("report");
    run(cli(&args).arg("--output").arg(&report), 2);
    assert!(!report.exists());
}

#[cfg(windows)]
#[test]
fn verbatim_windows_prefix_is_not_a_glob() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    assert!(root.to_str().unwrap().starts_with(r"\\?\"));
    fs::write(root.join("one.dax"), "1").unwrap();
    let out = run(
        cli(&["--json"]).arg(root.join("*.dax")).args(["-e", "2"]),
        0,
    );
    assert_eq!(results(&out).len(), 2);
}

#[test]
fn named_output_is_complete_or_unchanged_and_never_replaces_an_input() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let input = root.join("in.dax");
    let report = root.join("out.json");
    fs::write(&input, "1").unwrap();
    fs::hard_link(&input, root.join("alias")).unwrap();
    for alias in ["in.dax", "./in.dax", "alias"] {
        run(
            cli(&["--output", alias, "--overwrite", "in.dax"]).current_dir(root),
            3,
        );
        assert_eq!(fs::read(root.join(alias)).unwrap(), b"1");
    }
    run(
        cli(&["--output", "in.dax", "--overwrite", "-"])
            .current_dir(root)
            .stdin(File::open(&input).unwrap()),
        3,
    );
    assert_eq!(fs::read(&input).unwrap(), b"1");
    let args = ["--json", "--output", "out.json", "in.dax"];
    let out = run(cli(&args).current_dir(root), 0);
    assert!(out.stdout.is_empty());
    let original = fs::read(&report).unwrap();
    run(cli(&args).current_dir(root), 3);
    run(
        cli(&args)
            .args(["--overwrite", "missing"])
            .current_dir(root),
        3,
    );
    assert_eq!(fs::read(&report).unwrap(), original);
    run(
        cli(&args)
            .args(["--overwrite", "-e", "1 +"])
            .current_dir(root),
        1,
    );
    let data: Value = serde_json::from_slice(&fs::read(&report).unwrap()).unwrap();
    assert_eq!(data["results"][1]["valid"], false);
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[cfg(unix)]
#[test]
fn symlink_aliases_are_inputs_in_both_directions() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("original"), "1").unwrap();
    std::os::unix::fs::symlink("original", root.join("link")).unwrap();
    for (input, output) in [("link", "original"), ("original", "link")] {
        run(
            cli(&[input, "--output", output, "--overwrite"]).current_dir(root),
            3,
        );
    }
    assert!(root.join("link").is_symlink());
    assert_eq!(fs::read(root.join("original")).unwrap(), b"1");
}

#[test]
fn references_include_recovered_qualified_repeated_and_ambiguous_uses() {
    let out = run(
        &mut cli(&[
            "refs",
            "--json",
            "-e",
            "VAR x = [A] RETURN x + 'T t'[Z] + x +",
            "-e",
            "1",
        ]),
        0,
    );
    assert!(out.stderr.is_empty());
    let rows = results(&out);
    assert_eq!(rows[0]["valid"], false);
    let refs = rows[0]["refs"].as_array().unwrap();
    assert_eq!(
        refs.iter().map(|r| &r["name"]).collect::<Vec<_>>(),
        ["A", "x", "Z", "x"]
    );
    assert_eq!(refs[1]["binding"], "local");
    assert_eq!(refs[1]["declaration"], json!({"start":0,"end":11}));
    assert_eq!(refs[1]["declaration"], refs[3]["declaration"]);
    assert_eq!(refs[2]["binding"], "modelCandidate");
    assert_eq!(refs[2]["qualifier"], "T t");
    assert_eq!(refs[2]["span"], json!({"start":23,"end":31}));
    assert_eq!(rows[1]["refs"], json!([]));
    let out = run(
        &mut cli(&[
            "refs",
            "--json",
            "--query",
            "-e",
            "DEFINE VAR x = 1 VAR x = 2 EVALUATE {x}",
        ]),
        0,
    );
    let r = &results(&out)[0]["refs"][0];
    assert_eq!(r["binding"], "ambiguousLocal");
    assert!(r["declaration"].is_null());
}

#[test]
fn tree_edges_recovery_and_lossless_human_leaves() {
    let source = " /*😀*/ 1 +\r\n2 3 // tail\r\n";
    let compact = run(&mut cli(&["tree", "-e", source]), 0);
    let text = String::from_utf8(compact.stdout).unwrap();
    assert!(text.contains("BinaryExpression") && !text.contains("Trivia"));
    let full = run(&mut cli(&["tree", "--full", "-e", source]), 0);
    let text = String::from_utf8(full.stdout).unwrap();
    let recovered: String = text
        .lines()
        .filter_map(|line| {
            line.find('"')
                .map(|i| serde_json::from_str::<String>(&line[i..]).unwrap())
        })
        .collect();
    assert_eq!(recovered, source);
    let args = ["tree", "--format", "jsonl", "-e", source, "-e", "F(1"];
    let out = run(&mut cli(&args), 0);
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout, run(&mut cli(&args), 0).stdout);
    let wire = String::from_utf8(out.stdout).unwrap();
    assert!(!wire.contains("tail"));
    let rows: Vec<Value> = wire
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["schemaVersion"], 1);
    let tree = &rows[0]["tree"];
    let nodes = &tree["nodes"];
    let root = &nodes[tree["root"].as_u64().unwrap() as usize];
    let binary = &nodes[root["children"][0]["node"].as_u64().unwrap() as usize];
    assert_eq!(binary["kind"], "BinaryExpression");
    let tokens = &tree["tokens"];
    assert_eq!(
        tokens[binary["children"][1]["token"].as_u64().unwrap() as usize]["kind"],
        "PlusToken"
    );
    let eof = &tokens[root["children"][1]["token"].as_u64().unwrap() as usize];
    assert_eq!(
        nodes[eof["leading"][0]["structure"].as_u64().unwrap() as usize]["kind"],
        "SkippedTokens"
    );
    assert_eq!(rows[1]["tree"]["tokens"][3]["state"], "Missing");
    let tokens = run(&mut cli(&["tokens", "--json", "-e", "F(1"]), 0);
    assert_eq!(results(&tokens)[0]["tokens"], rows[1]["tree"]["tokens"]);
}
