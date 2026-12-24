use dax_analysis::{Analysis, FingerprintError, FingerprintMode::*, Fingerprints, InputError};
use dax_core::{
    DiagCode, Document, MAX_CANDIDATE_LENGTH, MAX_LEXICAL_ELEMENTS, ParseOptions, SourceKind,
    SourceKind::*,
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
