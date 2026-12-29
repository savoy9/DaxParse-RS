//! Whole format operation, including output validation but not the retained input.
#[path = "../../allocation_counter.rs"]
mod counter;

use dax_core::{Document, MAX_NESTING_DEPTH};
use dax_format::format;
use std::{hint::black_box, time::Instant};

fn run(shape: &str, size: usize, source: String) {
    let doc = Document::parse(source, Default::default()).unwrap();
    let operation = || format(black_box(&doc), Default::default(), &[]).unwrap();
    let output = operation();
    let before = counter::snapshot();
    drop(black_box(operation()));
    let after = counter::snapshot();
    let bytes = after.bytes - before.bytes;
    assert_eq!(bytes, after.freed - before.freed);
    let mut nanos = [0; 21];
    for sample in &mut nanos {
        let start = Instant::now();
        drop(black_box(operation()));
        *sample = start.elapsed().as_nanos();
    }
    nanos.sort_unstable();
    println!(
        "{shape},{size},{},{},{},{},{}",
        doc.source().len(),
        output.len(),
        nanos[10],
        after.calls - before.calls,
        bytes
    );
}

fn main() {
    println!("shape,size,input_bytes,output_bytes,median_ns,allocations,allocated_bytes");
    for size in [1024, 4096, 16384, 65536] {
        run("list", size, format!("{{{}0}}", "0,".repeat(size - 1)));
        run("chain", size, format!("{}0", "0+".repeat(size - 1)));
    }
    let depth = MAX_NESTING_DEPTH as usize;
    for size in [32, 64, 128, depth] {
        run(
            "spine",
            size,
            format!("{}0{}", "F(".repeat(size), ")".repeat(size)),
        );
    }
    let nested = format!("{}0{}", "F(".repeat(depth), ")".repeat(depth));
    for size in [1, 2, 4, 8] {
        run("depth-limit", size, vec![nested.as_str(); size].join("+"));
    }
}
