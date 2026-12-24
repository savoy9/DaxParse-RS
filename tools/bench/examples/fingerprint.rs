//! Synthetic Rust baseline. Run separately from the shared parser benchmark.
#[path = "../../allocation_counter.rs"]
mod counter;

use dax_analysis::{Analysis, FingerprintMode::*, LiteralMode};
use dax_core::{Document, ParseArena, ParseOptions, SourceKind, parse_into, validate_into};
use std::{hint::black_box, time::Instant};

fn main() {
    println!("shape,utf16,slots,operation,ns_per_doc,docs_per_sec,allocations,allocated_bytes");
    run("expression", "1+2", 2, true);
    run("expression", "VAR x=SUM(T[C]) RETURN x*1.25", 1, true);
    for units in [64, 192, 384, 640, 896, 1280, 1792, 2560, 3584, 6144, 12288] {
        for (shape, width) in [("narrow", 8), ("wide", 128)] {
            let (text, slots) = query(units, width);
            run(shape, &text, slots, true);
        }
        let (text, _) = query(units, 8);
        run("truncated", text.strip_suffix(')').unwrap(), 0, false);
        run("malformed", &text.replace("T[C]", "#[C]"), 0, false);
    }
    for (shape, width) in [("large_narrow", 8), ("large_wide", 128)] {
        let (text, slots) = query(262_144, width);
        run(shape, &text, slots, true);
    }
}

fn query(units: usize, width: usize) -> (String, usize) {
    let prefix = "EVALUATE TREATAS({";
    let suffix = "},T[C])";
    let available = units - prefix.len() - suffix.len() + 1;
    let slots = (available / width).max(1);
    let mut text = String::from(prefix);
    for i in 0..slots {
        let size = available / slots + usize::from(i < available % slots);
        text.push_str("\"😀");
        text.extend(std::iter::repeat_n('a', size - 5));
        text.push_str("\",");
    }
    text.pop();
    text.push_str(suffix);
    assert_eq!(text.encode_utf16().count(), units);
    (text, slots)
}

fn run(shape: &str, text: &str, slots: usize, valid: bool) {
    let options = ParseOptions {
        source_kind: if shape == "expression" {
            SourceKind::Expression
        } else {
            SourceKind::Query
        },
        ..Default::default()
    };
    let units = text.encode_utf16().count();
    let report = |operation: &str, f: &mut dyn FnMut()| {
        let samples = (200_000 / units).clamp(32, 10_000);
        f();
        let before = counter::snapshot();
        f();
        let after = counter::snapshot();
        let calls = after.calls - before.calls;
        let bytes = after.bytes - before.bytes;
        let mut times = [0; 5];
        for t in &mut times {
            let start = Instant::now();
            for _ in 0..samples {
                f();
            }
            *t = start.elapsed().as_nanos();
        }
        times.sort_unstable();
        let ns = times[2] as f64 / samples as f64;
        let slots = if valid {
            slots.to_string()
        } else {
            String::new()
        };
        println!(
            "{shape},{units},{slots},{operation},{ns:.1},{:.0},{calls},{bytes}",
            1e9 / ns
        );
    };
    let mut arena = ParseArena::default();
    report("validate", &mut || {
        validate_into(black_box(text), options, &mut arena);
        black_box(&arena);
    });
    let mut arena = ParseArena::default();
    report("parse", &mut || {
        black_box(parse_into(black_box(text), options, &mut arena));
    });
    let parse = || Document::parse(black_box(text).to_owned(), options).unwrap();
    report("open", &mut || {
        let doc = parse();
        assert_eq!(black_box(Analysis::new(&doc)).is_ok(), valid);
    });
    if !valid {
        return;
    }
    let doc = parse();
    let analysis = Analysis::new(&doc).unwrap();
    for (level, l1, l2) in [
        ("l1", Digest, Skip),
        ("l2", Skip, Digest),
        ("both", Digest, Digest),
    ] {
        report(&format!("retained_{level}"), &mut || {
            black_box(black_box(&analysis).fingerprints(l1, l2).unwrap());
        });
        report(&format!("combined_{level}"), &mut || {
            let doc = parse();
            let a = Analysis::new(&doc).unwrap();
            black_box(a.fingerprints(l1, l2).unwrap());
        });
    }
    let check = analysis
        .inspect_literals(Skip, Skip, LiteralMode::Both)
        .unwrap();
    assert_eq!(check.inventory.unwrap().len(), slots);
    assert_eq!(check.template.unwrap().placeholders.len(), slots);
    for (operation, l2, mode) in [
        ("retained_inventory", Skip, LiteralMode::Inventory),
        ("retained_l2_inventory", Digest, LiteralMode::Inventory),
        ("retained_l2_template", Digest, LiteralMode::Template),
        ("retained_l2_inspection", Digest, LiteralMode::Both),
    ] {
        report(operation, &mut || {
            black_box(
                black_box(&analysis)
                    .inspect_literals(Skip, l2, mode)
                    .unwrap(),
            );
        });
    }
}
