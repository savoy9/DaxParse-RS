//! Synthetic Rust baseline. Run separately from the shared parser benchmark.
#[path = "../../allocation_counter.rs"]
mod counter;

use dax_analysis::{Analysis, FingerprintMode::*, LiteralMode};
use dax_core::{Document, ParseArena, ParseOptions, SourceKind, parse_into, validate_into};
use std::{hint::black_box, io, time::Instant};

fn main() {
    println!(
        "shape,utf16,slots,operation,rows,p50_ns,p95_ns,exec_s,utf16_s,allocations,allocated_bytes,live_heap_bytes"
    );
    if std::env::args().nth(1).as_deref() == Some("--stdin") {
        for line in io::stdin().lines() {
            let line = line.unwrap();
            let mut parts = line.splitn(3, '\t');
            let shape = parts.next().unwrap();
            let slots = parts.next().unwrap().parse().unwrap();
            run(shape, parts.next().unwrap(), slots);
        }
        return;
    }
    run("expression", "1+2", 2);
    run("expression", "VAR x=SUM(T[C]) RETURN x*1.25", 1);
    for units in [64, 192, 384, 640, 896, 1280, 1792, 2560, 3584, 6144, 12288] {
        for (shape, width) in [("narrow", 8), ("wide", 128)] {
            let (text, slots) = query(units, width);
            run(shape, &text, slots);
        }
        let (text, _) = query(units, 8);
        run("truncated", text.strip_suffix(')').unwrap(), 0);
        run("malformed", &text.replace("T[C]", "#[C]"), 0);
    }
    for (shape, width) in [("large_narrow", 8), ("large_wide", 128)] {
        let (text, slots) = query(262_144, width);
        run(shape, &text, slots);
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

fn run(shape: &str, text: &str, slots: usize) {
    let options = ParseOptions {
        source_kind: match shape {
            "expression" => SourceKind::Expression,
            "measure" => SourceKind::Measure,
            _ => SourceKind::Query,
        },
        ..Default::default()
    };
    let case = Case {
        shape,
        units: text.encode_utf16().count(),
        slots,
    };
    let mut arena = ParseArena::default();
    case.report("validate", || {
        validate_into(black_box(text), options, &mut arena);
        black_box(&arena);
    });
    let mut arena = ParseArena::default();
    case.report("parse", || {
        black_box(parse_into(black_box(text), options, &mut arena));
    });
    let parse = || Document::parse(black_box(text).to_owned(), options).unwrap();
    case.report("open", || {
        let doc = parse();
        black_box(Analysis::new(&doc).is_ok());
        doc
    });
    let doc = parse();
    let result = Analysis::new(&doc);
    if matches!(shape, "truncated" | "malformed" | "limit") {
        assert_eq!(result.err().unwrap().is_limit_exceeded(), shape == "limit");
        return;
    }
    let analysis = result.unwrap();
    case.report("scope", || {
        let fresh = Analysis::new(black_box(&doc)).unwrap();
        black_box(fresh.occurrences());
        fresh
    });
    for (level, l1, l2) in [
        ("l1", Digest, Skip),
        ("l2", Skip, Digest),
        ("both", Digest, Digest),
        ("l1_canonical", Canonical, Skip),
        ("l2_canonical", Skip, Canonical),
        ("canonical", Canonical, Canonical),
    ] {
        case.report(&format!("retained_{level}"), || {
            black_box(&analysis).fingerprints(l1, l2).unwrap()
        });
        case.report(&format!("combined_{level}"), || {
            let doc = parse();
            let a = Analysis::new(&doc).unwrap();
            a.fingerprints(l1, l2).unwrap()
        });
    }
    let keys = analysis.fingerprints(Digest, Digest).unwrap();
    assert!(keys.normalized.unwrap().canonical.is_none());
    assert!(keys.parameterized.unwrap().canonical.is_none());
    let check = analysis
        .inspect_literals(Skip, Skip, LiteralMode::Both)
        .unwrap();
    let template = check.template.unwrap();
    assert_eq!(template.placeholders.len(), slots);
    let inventory = check.inventory.unwrap();
    assert!(inventory.iter().filter_map(|l| l.slot).eq(0..slots as u32));
    for (operation, l2, mode) in [
        ("retained_inventory", Skip, LiteralMode::Inventory),
        ("retained_template", Skip, LiteralMode::Template),
        ("retained_l2_inventory", Digest, LiteralMode::Inventory),
        ("retained_l2_template", Digest, LiteralMode::Template),
        ("retained_l2_inspection", Digest, LiteralMode::Both),
    ] {
        case.report(operation, || {
            black_box(&analysis)
                .inspect_literals(Skip, l2, mode)
                .unwrap()
        });
    }
}

struct Case<'a> {
    shape: &'a str,
    units: usize,
    slots: usize,
}

impl Case<'_> {
    fn report<T>(&self, operation: &str, mut f: impl FnMut() -> T) {
        let Self {
            shape,
            units,
            slots,
        } = *self;
        drop(black_box(f()));
        let before = counter::snapshot();
        let result = black_box(f());
        let after = counter::snapshot();
        drop(result);
        let calls = after.calls - before.calls;
        let bytes = after.bytes - before.bytes;
        let live = bytes - (after.freed - before.freed);
        if matches!(operation, "parse" | "validate") {
            assert_eq!(calls, 0, "{shape} {operation}");
        }
        let rows = (80_000 / units).clamp(1, 10_000);
        let mut times = [0; 21];
        for t in &mut times {
            let start = Instant::now();
            for _ in 0..rows {
                drop(black_box(f()));
            }
            *t = start.elapsed().as_nanos();
        }
        times.sort_unstable();
        let ns = times[10] as f64 / rows as f64;
        let p95 = times[19] as f64 / rows as f64;
        println!(
            "{shape},{units},{slots},{operation},{rows},{ns:.1},{p95:.1},{:.0},{:.0},{calls},{bytes},{live}",
            1e9 / ns,
            1e9 * units as f64 / ns
        );
    }
}
