use dax_analysis::{
    Analysis, FingerprintError, FingerprintMode::*, Fingerprints, InputError, LiteralMode,
    LiteralRole, Operand,
};
use dax_core::{
    DiagCode, Document, MAX_CANDIDATE_LENGTH, MAX_LEXICAL_ELEMENTS, ParseOptions, SourceKind,
    SourceKind::*, TokenKind as K,
};
use serde_json::Value;
use xxhash_rust::xxh3::xxh3_128_with_seed;

fn document(source: &str, source_kind: SourceKind) -> Document {
    Document::parse(
        source.into(),
        ParseOptions {
            source_kind,
            ..Default::default()
        },
    )
    .unwrap()
}

fn keys(source: &str, kind: SourceKind) -> Fingerprints {
    let doc = document(source, kind);
    Analysis::new(&doc)
        .unwrap()
        .fingerprints(Canonical, Canonical)
        .unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// Read the protocol independently: consume every advertised child, skipping
// payloads rather than searching for tag bytes inside user text.
fn slots(stream: &[u8]) -> Vec<usize> {
    let mut bytes = &stream[9..];
    let mut remaining = 1;
    let mut literal = 0;
    let mut slots = Vec::new();
    while remaining > 0 {
        remaining -= 1;
        let tag = bytes[0];
        bytes = &bytes[1..];
        if (0xa0..=0xa4).contains(&tag) {
            slots.push(literal);
            literal += 1;
            continue;
        }
        let value = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        bytes = &bytes[4..];
        match tag {
            0x01..=0x44 => remaining += value,
            0x83 | 0x84 => {}
            0x80..=0x82 | 0x85 | 0x86 | 0x90..=0x94 => {
                literal += usize::from(tag >= 0x90);
                bytes = &bytes[value..];
            }
            _ => panic!("unknown tag {tag:x}"),
        }
    }
    assert!(bytes.is_empty());
    slots
}

#[test]
fn shared_v1_vectors() {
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
    let mut valid = Vec::new();
    for line in include_str!("../../../fixtures/fingerprint-v1.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let index = kinds
            .iter()
            .position(|kind| format!("{kind:?}") == row["kind"])
            .unwrap();
        let kind = kinds[index];
        let Some(source) = row["source"].as_str() else {
            assert!(row["source"].is_null() && row["status"] == "null");
            continue;
        };
        let doc = document(source, kind);
        let a = match Analysis::new(&doc) {
            Err(InputError::Empty) => {
                assert_eq!(row["status"], "empty", "{id}");
                continue;
            }
            Err(InputError::Invalid(ds)) => {
                assert_eq!(row["status"], "invalid", "{id}");
                assert_eq!(ds, doc.diagnostics());
                continue;
            }
            Ok(a) => a,
        };
        assert_eq!(row["status"], "valid", "{id}");
        let both = a.fingerprints(Canonical, Canonical).unwrap();
        let first = a.fingerprints(Digest, Skip).unwrap();
        let second = a.fingerprints(Skip, Digest).unwrap();
        assert!(first.parameterized.is_none() && second.normalized.is_none());
        for (level, key, single) in [
            (
                1,
                both.normalized.as_ref().unwrap(),
                first.normalized.unwrap(),
            ),
            (
                2,
                both.parameterized.as_ref().unwrap(),
                second.parameterized.unwrap(),
            ),
        ] {
            let bytes = key.canonical.as_ref().unwrap();
            assert_eq!((key.version, key.level, key.source_kind), (1, level, kind));
            assert_eq!(&bytes[..6], b"DAXFP\0");
            assert_eq!(bytes[6..9], [1, level, 0x11 + index as u8]);
            assert_eq!(single.digest, key.digest, "{id}");
            assert!(single.canonical.is_none());
            assert_eq!(
                key.digest,
                xxh3_128_with_seed(bytes, 0).to_be_bytes(),
                "{id}"
            );
            if let Some(golden) = row.get("golden") {
                let expected = &golden[format!("l{level}")];
                assert_eq!(hex(bytes), expected[0], "{id}");
                assert_eq!(hex(&key.digest), expected[1], "{id}");
            }
            let actual = slots(bytes);
            if level == 1 {
                assert!(actual.is_empty());
            } else {
                assert_eq!(serde_json::json!(actual), row["slots"], "{id}");
                check_inspection(&doc, &a, &both, &actual);
            }
        }
        assert_eq!(both, keys(source, kind), "{id}");
        valid.push((
            row,
            both.normalized.unwrap().canonical.unwrap(),
            both.parameterized.unwrap().canonical.unwrap(),
        ));
    }
    for (a, a1, a2) in &valid {
        for (b, b1, b2) in &valid {
            assert_eq!(a1 == b1, a["l1"] == b["l1"], "{} vs {}", a["id"], b["id"]);
            assert_eq!(a2 == b2, a["l2"] == b["l2"], "{} vs {}", a["id"], b["id"]);
            if a1 == b1 {
                assert_eq!(a2, b2);
            }
        }
    }
}

fn check_inspection(doc: &Document, a: &Analysis<'_>, keys: &Fingerprints, slots: &[usize]) {
    let source = doc.source();
    let all = a
        .inspect_literals(Canonical, Canonical, LiteralMode::Both)
        .unwrap();
    assert_eq!(&all.fingerprints, keys, "{source}");
    let inventory = a
        .inspect_literals(Skip, Skip, LiteralMode::Inventory)
        .unwrap();
    assert!(inventory.template.is_none());
    assert!(
        inventory.fingerprints.normalized.is_none()
            && inventory.fingerprints.parameterized.is_none()
    );
    assert_eq!(inventory.inventory, all.inventory);
    let only = a
        .inspect_literals(Skip, Skip, LiteralMode::Template)
        .unwrap();
    assert!(only.inventory.is_none());
    assert_eq!(only.template, all.template);
    let records = all.inventory.unwrap();
    let template = all.template.unwrap();
    let tokens: Vec<_> = doc
        .arena()
        .tokens
        .iter()
        .filter(|t| t.kind.is_literal())
        .collect();
    assert_eq!(records.len(), tokens.len());
    assert_eq!(template.placeholders.len(), slots.len());
    let mut cursor = 0;
    let mut rendered = 0;
    for (index, (r, t)) in records.iter().zip(tokens).enumerate() {
        assert_eq!(
            (r.category, r.span, r.spelling),
            (t.kind, t.span, t.span.text(source))
        );
        assert_eq!(
            r.slot,
            slots.binary_search(&index).ok().map(|n| n as u32),
            "{source}"
        );
        assert_eq!(r.role == LiteralRole::Value, r.slot.is_some());
        if let Some(slot) = r.slot {
            let marker = template.placeholders[slot as usize];
            assert_eq!(
                &template.text[rendered..marker.start as usize],
                &source[cursor..r.span.start as usize]
            );
            assert!(
                marker
                    .text(&template.text)
                    .strip_prefix("@p")
                    .unwrap()
                    .parse::<u32>()
                    .is_ok()
            );
            cursor = r.span.end() as usize;
            rendered = marker.end() as usize;
        }
    }
    assert_eq!(&template.text[rendered..], &source[cursor..]);
}

#[test]
fn only_slot_spans_change_even_with_late_and_repeated_external_parameters() {
    let source =
        " /*😀*/ ROW(\"Revenue\", 100) + -100 + @P0 + @ /*x*/ p2 + @p0 + 'T''s'[A] + 3 // end\r\n";
    let doc = document(source, Expression);
    let out = Analysis::new(&doc)
        .unwrap()
        .inspect_literals(Skip, Digest, LiteralMode::Both)
        .unwrap();
    let rows = out.inventory.unwrap();
    assert_eq!(rows[0].role, LiteralRole::OutputName);
    assert_eq!(rows[1].span.start as usize, source.find("100").unwrap());
    assert_eq!(rows[1].slot, Some(0));
    assert_eq!(rows[2].slot, Some(1));
    assert_eq!(rows[2].operator, Some((K::MinusToken, Operand::Unary)));
    assert_eq!(rows[2].call, None);
    let t = out.template.unwrap();
    assert_eq!(
        t.text,
        " /*😀*/ ROW(\"Revenue\", @p1) + -@p3 + @P0 + @ /*x*/ p2 + @p0 + 'T''s'[A] + @p4 // end\r\n"
    );
    assert_eq!(
        t.placeholders
            .iter()
            .map(|s| s.text(&t.text))
            .collect::<Vec<_>>(),
        ["@p1", "@p3", "@p4"]
    );
    assert!(out.fingerprints.parameterized.unwrap().canonical.is_none());
}

#[test]
fn edited_revision_recomputes_slots_and_reserved_numbers_or_rejects_everything() {
    let mut doc = document("EVALUATE {1} EVALUATE {@p0}", Query);
    let template = |doc: &Document| {
        Analysis::new(doc)
            .unwrap()
            .inspect_literals(Skip, Skip, LiteralMode::Template)
            .unwrap()
            .template
            .unwrap()
            .text
    };
    let first = template(&doc);
    doc.update("EVALUATE {1} EVALUATE {".into()).unwrap();
    assert_eq!(
        Analysis::new(&doc).err(),
        Some(InputError::Invalid(doc.diagnostics()))
    );
    doc.update("EVALUATE {1} EVALUATE {1}".into()).unwrap();
    assert_eq!(first, "EVALUATE {@p1} EVALUATE {@p0}");
    assert_eq!(template(&doc), "EVALUATE {@p0} EVALUATE {@p1}");
}

#[test]
fn nearest_call_and_immediate_operator_do_not_leak_across_expressions() {
    let source = r#"TOPN(5, F(,TREATAS({"😀""a","😀""a"},T[C]), ((01)) > 1.0, dt"2025-01-01", -2E+3), [C], ((1)))"#;
    let doc = document(source, Expression);
    let out = Analysis::new(&doc)
        .unwrap()
        .inspect_literals(Skip, Skip, LiteralMode::Both)
        .unwrap();
    let rows = out.inventory.unwrap();
    let calls: Vec<_> = rows
        .iter()
        .map(|r| {
            let (name, i) = r.call.unwrap();
            (name.text(source), i)
        })
        .collect();
    assert_eq!(
        calls,
        [
            ("TOPN", 0),
            ("TREATAS", 0),
            ("TREATAS", 0),
            ("F", 2),
            ("F", 2),
            ("F", 3),
            ("F", 4),
            ("TOPN", 3)
        ]
    );
    assert_eq!(rows[1].value, "😀\"a");
    assert_eq!(rows[1].spelling, "\"😀\"\"a\"");
    assert_eq!(rows[2].operator, None);
    assert_eq!(rows[3].operator, Some((K::GreaterThanToken, Operand::Left)));
    assert_eq!(
        rows[4].operator,
        Some((K::GreaterThanToken, Operand::Right))
    );
    assert_eq!(rows[3].value, "01");
    assert_eq!(rows[5].value, "2025-01-01");
    assert_eq!(rows[6].value, "2E+3");
    assert_eq!(rows[7].role, LiteralRole::SortDirection);
    assert_eq!(
        out.template.unwrap().text,
        "TOPN(@p0, F(,TREATAS({@p1,@p2},T[C]), ((@p3)) > @p4, @p5, -@p6), [C], ((1)))"
    );
}

#[test]
fn uncertain_roles_are_not_names_or_generic_arguments() {
    use LiteralRole::*;
    for (kind, source, expected) in [
        (
            Expression,
            "SELECTCOLUMNS(T,F(1),\"A\",2)",
            &[Value, Uncertain, Uncertain][..],
        ),
        (Expression, "DATATABLE(\"N\",1,2)", &[Uncertain; 3]),
        (
            Expression,
            "ROLLUPADDISSUBTOTAL(,[A],\"A\",ROLLUPGROUP([B]),\"B\",F(),\"C\",[D],\"D\")",
            &[OutputName, OutputName, Uncertain, Uncertain],
        ),
        (
            Query,
            "DEFINE FUNCTION ROLLUPGROUP=(x)=>x EVALUATE ROLLUPADDISSUBTOTAL(ROLLUPGROUP([A]),\"A\")",
            &[Uncertain],
        ),
        (
            Query,
            "DEFINE FUNCTION ROW=(x)=>x EVALUATE ROW(\"A\")",
            &[Value],
        ),
        (
            Expression,
            "Unknown(\"A\") + Demo.ROW(\"B\")",
            &[Value, Value],
        ),
        (Expression, "ROW(\"Revenue\", [Revenue])", &[OutputName]),
    ] {
        let doc = document(source, kind);
        let a = Analysis::new(&doc).unwrap();
        let out = a
            .inspect_literals(Skip, Canonical, LiteralMode::Both)
            .unwrap();
        let actual: Vec<_> = out.inventory.unwrap().iter().map(|r| r.role).collect();
        assert_eq!(actual, expected, "{source}");
        let bytes = out.fingerprints.parameterized.unwrap().canonical.unwrap();
        let expected_slots = slots(&bytes);
        assert_eq!(
            expected_slots,
            expected
                .iter()
                .enumerate()
                .filter_map(|(i, r)| (*r == Value).then_some(i))
                .collect::<Vec<_>>()
        );
        if expected_slots.is_empty() {
            let template = out.template.unwrap();
            assert_eq!(template.text, source);
            assert!(template.placeholders.is_empty());
        }
    }
}

#[test]
fn only_direct_literals_in_proven_positions_are_protected() {
    for (source, expected) in [
        ("ROW(1,2,,3,4)", &[1, 2][..]),
        (
            "SELECTCOLUMNS(T,T[A].[B],\"N\",ROW(\"X\",2),\"M\",3)",
            &[2, 4],
        ),
        ("SUMMARIZE(T,,\"N\",1,\"M\",F(2))", &[3]),
        ("SUMMARIZECOLUMNS([A],\"N\",,\"M\",2,[B],\"P\",3)", &[2]),
        ("DATATABLE(\"X\",1,({{2}}))", &[1, 2]),
        ("DATATABLE(\"X\",1,2)", &[]),
        ("DATATABLE(\"X\",1,2,{{3}})", &[3]),
        ("ROLLUPADDISSUBTOTAL(1,2,F(3),\"N\")", &[2]),
        ("TOPN(5,T,[X],(1,2),[Y],-3,[Z],((4)))", &[0, 1, 2, 3]),
        ("RANKX(T,[X],,1,2,3)", &[1, 2]),
        ("ADDCOLUMNS(T,F(1),ROW(\"X\",2),3,4)", &[0, 2, 4]),
    ] {
        let l2 = keys(source, Expression).parameterized.unwrap();
        assert_eq!(slots(&l2.canonical.unwrap()), expected, "{source}");
    }
}

#[test]
fn ordinals_include_duplicates_but_exclude_nonlocals() {
    let source = "DEFINE MEASURE T[M]=1 VAR x=2 VAR X=3 FUNCTION F=(p)=>x+p EVALUATE {VAR x=x RETURN x+@x+x[M]}";
    let renamed = "DEFINE MEASURE T[M]=1 VAR X=2 VAR x=3 FUNCTION F=(q)=>'X'+q EVALUATE {VAR y='x' RETURN y+@x+x[M]}";
    let both = keys(source, Query);
    assert_eq!(both, keys(renamed, Query));
    let bytes = hex(&both.normalized.unwrap().canonical.unwrap());
    assert_eq!(bytes.matches("850100000078").count(), 2);
    assert_eq!(bytes.matches("860100000078").count(), 2);
    for atom in ["8302000000", "8402000000", "8303000000", "8403000000"] {
        assert!(bytes.contains(atom), "{atom}");
    }
    for changed in [source.replace("@x", "@y"), source.replace("x[M]", "y[M]")] {
        assert_ne!(both.parameterized, keys(&changed, Query).parameterized);
    }
    assert_ne!(
        keys("DEFINE VAR a=1 VAR a=2 EVALUATE T", Query),
        keys("DEFINE VAR b=1 VAR b=2 EVALUATE T", Query)
    );
}

#[test]
fn contextual_arguments_preserve_order_without_literal_slots_or_new_tags() {
    let src = "EVALUATE F(ROWS COLUMNS, ASC BLANKS LAST, T.DIST.2T(1, 2), VAR.P(T[X]))";
    let original = keys(src, Query);
    assert_eq!(original, keys(&src.to_ascii_lowercase(), Query));
    assert_eq!(
        slots(
            original
                .parameterized
                .as_ref()
                .unwrap()
                .canonical
                .as_ref()
                .unwrap()
        ),
        [0, 1]
    );
    for changed in [
        src.replace("ROWS COLUMNS", "COLUMNS ROWS"),
        src.replace("LAST", "FIRST"),
        src.replace("ASC", "DESC"),
        src.replace("2T", "RT"),
    ] {
        assert_ne!(original.parameterized, keys(&changed, Query).parameterized);
    }
}

#[test]
fn query_clauses_and_annotations_survive_normalization() {
    let source = "DEFINE FUNCTION F=(x: VAL,y=2)=>x+y FORMAT_STRING=\"0\" EVALUATE {F(1)} WITH VISUAL SHAPE AXIS 0 GROUP [a] TOTAL [b] ORDER BY [a] DESC BLANKS FIRST DENSIFY [d] ORDER BY [a] START AT 1";
    let original = keys(source, Query);
    for omitted in [
        " FORMAT_STRING=\"0\"",
        " TOTAL [b]",
        " BLANKS FIRST",
        " START AT 1",
    ] {
        let other = keys(&source.replace(omitted, ""), Query);
        assert_ne!(original.parameterized, other.parameterized);
    }
    assert_eq!(original, keys(&source.replace("VAL", "val"), Query));
}

#[test]
fn lexer_limits_preserve_diagnostics_and_reject_analysis() {
    let check = |source, expected| {
        let doc = Document::parse(source, Default::default()).unwrap();
        let error = Analysis::new(&doc).err().unwrap();
        assert_eq!(error, InputError::Invalid(doc.diagnostics()));
        assert!(doc.diagnostics().iter().any(|d| d.code == expected));
        assert!(error.is_limit_exceeded());
    };

    check(
        "x".repeat(MAX_CANDIDATE_LENGTH as usize + 1),
        DiagCode::CandidateLengthExceeded,
    );
    // Alternate trivia kinds to reach the element cap without a million syntax nodes.
    check(
        " \n".repeat(MAX_LEXICAL_ELEMENTS as usize / 2) + "1",
        DiagCode::ElementCountExceeded,
    );
}

#[test]
fn deep_wide_and_rejected_revisions() {
    for source in [
        format!("1{}", "+1".repeat(20_000)),
        format!("{{{}1}}", "1,".repeat(20_000)),
    ] {
        let doc = document(&source, Expression);
        let a = Analysis::new(&doc).unwrap();
        let both = a.fingerprints(Digest, Canonical).unwrap();
        assert!(both.normalized.unwrap().canonical.is_none());
        let l2 = both.parameterized.unwrap();
        let bytes = l2.canonical.unwrap();
        assert_eq!(slots(&bytes).len(), 20_001);
        assert_eq!(l2.digest, xxh3_128_with_seed(&bytes, 0).to_be_bytes());
        let out = a.inspect_literals(Skip, Skip, LiteralMode::Both).unwrap();
        let rows = out.inventory.unwrap();
        assert_eq!(rows.len(), 20_001);
        assert_eq!(rows.last().unwrap().slot, Some(20_000));
        let template = out.template.unwrap();
        assert_eq!(template.placeholders.len(), 20_001);
        assert_eq!(
            template.placeholders[20_000].text(&template.text),
            "@p20000"
        );
    }
    let mut doc = document("VAR a=1 RETURN a", Expression);
    let a = Analysis::new(&doc).unwrap();
    assert_eq!(a.fingerprints(Skip, Skip), Err(FingerprintError::NoLevels));
    let original = a.fingerprints(Digest, Digest).unwrap();
    doc.update("VAR b=1 RETURN a".into()).unwrap();
    assert_ne!(
        original,
        Analysis::new(&doc)
            .unwrap()
            .fingerprints(Digest, Digest)
            .unwrap()
    );
    doc.update("(".repeat(300) + "1" + &")".repeat(300))
        .unwrap();
    let error = Analysis::new(&doc).err().unwrap();
    assert!(error.is_limit_exceeded());
    assert_eq!(error, InputError::Invalid(doc.diagnostics()));
    doc.update("1+".into()).unwrap();
    assert!(!Analysis::new(&doc).err().unwrap().is_limit_exceeded());
}
