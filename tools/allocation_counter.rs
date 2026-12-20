use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Counts {
    pub calls: usize,
    pub bytes: usize,
    pub freed: usize,
}

thread_local! {
    // Exclude concurrent allocations made by the test harness.
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { calls: 0, bytes: 0, freed: 0 }) };
}

pub fn snapshot() -> Counts {
    COUNTS.get()
}

struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;

// SAFETY: forward the original pointers and layouts unchanged. Const, drop-free
// thread-local counters need no allocation. Default realloc calls alloc/dealloc.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut c = snapshot();
        c.calls = c.calls.wrapping_add(1);
        c.bytes = c.bytes.wrapping_add(layout.size());
        COUNTS.set(c);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let mut c = snapshot();
        c.freed = c.freed.wrapping_add(layout.size());
        COUNTS.set(c);
        unsafe { System.dealloc(ptr, layout) }
    }
}
