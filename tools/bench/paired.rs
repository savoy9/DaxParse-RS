//! Standalone so the identical driver can link either revision of dax-core.
use dax_core::{
    ParseArena, ParseOptions, ReducedReferences, SourceKind, parse_into, validate_into,
};
use std::{hint::black_box, time::Instant};

fn main() {
    for (kind, source, count) in [
        (
            SourceKind::Expression,
            "SUM(Sales[Amount])".to_owned(),
            50000,
        ),
        (SourceKind::Query, "EVALUATE {1,2,3}\n".repeat(100), 500),
    ] {
        let options = ParseOptions {
            source_kind: kind,
            ..Default::default()
        };
        let mut tree = ParseArena::default();
        let mut refs = ReducedReferences::default();
        for mode in 0..3 {
            for _ in 0..2 {
                let start = Instant::now();
                for _ in 0..count {
                    if mode == 2 {
                        black_box(refs.extract(black_box(&source), options, &mut tree).count());
                    } else if mode == 1 {
                        validate_into(black_box(&source), options, &mut tree);
                    } else {
                        black_box(parse_into(black_box(&source), options, &mut tree));
                    }
                }
                print!("{} ", start.elapsed().as_nanos() / count);
            }
        }
    }
    println!();
}
