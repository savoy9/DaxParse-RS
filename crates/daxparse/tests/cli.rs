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
        &["-", "-"],
        &["--unknown"],
        &["-e"],
    ] {
        let out = run(&mut cli(args), 2);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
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
