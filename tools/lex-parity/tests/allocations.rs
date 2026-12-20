use dax_core::{LexOptions, ParseArena, ParseOptions, SourceKind, lex_into, parse_into};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

struct Counter;
thread_local! {
    // Exclude concurrent allocations made by the test harness.
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}
#[global_allocator]
static ALLOCATOR: Counter = Counter;

// SAFETY: forward every request unchanged to System, including deallocation.
// The const-initialized, drop-free counter needs no allocation on this target.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get().wrapping_add(1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[test]
fn warmed_lexer_and_parser_reuse_storage_even_during_recovery() {
    let mut arena = ParseArena::default();
    let rows = [
        "/// doc\nDEFINE MEASURE 'O''Brien'[Net] = SUM([Amount]) /*\n*/ EVALUATE {1, 2}",
        "\u{1f600} # \u{feff} ? /* open",
        "dt\"2026\" <> 1.56e-10",
        "",
    ];
    for row in rows {
        lex_into(row, LexOptions::default(), &mut arena);
    }
    let before = ALLOCATIONS.get();
    for _ in 0..100 {
        for row in rows {
            lex_into(black_box(row), LexOptions::default(), &mut arena);
            black_box(&arena);
        }
    }
    let after = ALLOCATIONS.get();
    assert_eq!(after - before, 0);
    assert_eq!(arena.tokens.len(), 1);
    assert!(
        arena.trivia.is_empty()
            && arena.diagnostics.is_empty()
            && arena.diagnostic_owners.is_empty()
    );

    let cases = [
        (SourceKind::Query, rows[0]),
        (SourceKind::Expression, rows[1]),
        (
            SourceKind::UdfBody,
            "(x: scalar val scalar more, [y]) => VAR z = f(g(1)) RETURN z",
        ),
        (SourceKind::Expression, "1^2^3^4^5"),
        (SourceKind::FormulaDefinition, "Sales[Net] = SUM([Amount])"),
        (SourceKind::VisualCalculation, ""),
    ];
    let run = |arena: &mut ParseArena| {
        for (source_kind, source) in cases {
            let options = ParseOptions {
                source_kind,
                max_depth: 2,
                ..Default::default()
            };
            black_box(parse_into(black_box(source), options, arena));
        }
    };
    run(&mut arena);
    let before = ALLOCATIONS.get();
    for _ in 0..100 {
        run(&mut arena);
    }
    let after = ALLOCATIONS.get();
    assert_eq!(after - before, 0);
    assert_eq!(arena.diagnostics.len(), 1);
    assert!(arena.skipped.is_empty());

    let root = parse_into("# 1 + 2", ParseOptions::default(), &mut arena);
    let before = ALLOCATIONS.get();
    let eof = arena.find_token(root, 7, false).unwrap();
    let after = ALLOCATIONS.get();
    assert_eq!(
        arena.tokens[eof.index()].kind,
        dax_core::TokenKind::EndOfFileToken
    );
    assert_eq!(
        after - before,
        0,
        "looking up the root EOF should not allocate"
    );
}
