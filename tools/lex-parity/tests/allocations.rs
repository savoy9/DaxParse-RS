use dax_core::{LexOptions, ParseArena, lex_into};
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counter;
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
#[global_allocator]
static ALLOCATOR: Counter = Counter;

// SAFETY: forward every request unchanged to System, including deallocation.
// Atomic increments do not allocate. Default realloc and alloc_zeroed call alloc.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

// Keep this test in its own executable to exclude other tests' allocations.
#[test]
fn warmed_lexer_reuses_storage_even_during_recovery() {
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
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..100 {
        for row in rows {
            lex_into(black_box(row), LexOptions::default(), &mut arena);
            black_box(&arena);
        }
    }
    let after = ALLOCATIONS.load(Ordering::Relaxed);
    assert_eq!(after - before, 0);
    assert_eq!(arena.tokens.len(), 1);
    assert!(
        arena.trivia.is_empty()
            && arena.diagnostics.is_empty()
            && arena.diagnostic_owners.is_empty()
    );
}
