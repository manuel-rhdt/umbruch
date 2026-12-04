//! The crate does not allocate: the layout service gives it the room it works in. These tests
//! count the allocations of the thread that runs them while the crate works.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use umbruch_paginate::paragraph::{break_paragraph, BreakOpportunity, GlueTotals, LineStart, SearchWorkspace};

struct Counting;

thread_local! {
    /// The allocations of the thread while it counts (`None` while it does not).
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
}

fn note() {
    // (`try_with`: the thread may be ending, and its locals gone)
    let _ = COUNT.try_with(|count| count.set(count.get().map(|count| count + 1)));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocations that `work` makes on this thread.
fn allocations(work: impl FnOnce()) -> usize {
    COUNT.set(Some(0));
    work();
    COUNT.replace(None).unwrap()
}

/// A paragraph of `words` words of the widths 10 to 40, a space of 5 between them that can stretch
/// by 3 and shrink by 2, and a hyphen inside every third word.
struct Paragraph {
    opportunities: Vec<BreakOpportunity>,
    /// The position of every opportunity, and the number of spaces in front of it.
    positions: Vec<(f64, f64)>,
}

impl Paragraph {
    fn new(words: usize) -> Paragraph {
        let mut opportunities = vec![BreakOpportunity::default()];
        let mut positions = vec![(0.0, 0.0)];
        let (mut position, mut spaces) = (0.0, 0.0);
        for word in 0..words {
            let width = 10.0 + (word * 7 % 31) as f64;
            if word % 3 == 2 {
                position += width / 2.0;
                opportunities.push(BreakOpportunity { hyphen: true, penalty: 50, ..Default::default() });
                positions.push((position, spaces));
                position += width / 2.0;
            } else {
                position += width;
            }
            opportunities.push(BreakOpportunity { forced: word + 1 == words, ..Default::default() });
            positions.push((position, spaces));
            position += 5.0;
            spaces += 1.0;
        }
        Paragraph { opportunities, positions }
    }

    fn metrics(&self, from: usize, to: usize) -> Option<(f64, GlueTotals)> {
        let ((start, spaces_before), (end, spaces)) = (self.positions[from], self.positions[to]);
        let start = if from == 0 { start } else { start + 5.0 };
        let inside = (spaces - spaces_before - if from == 0 { 0.0 } else { 1.0 }).max(0.0);
        Some((end - start, GlueTotals { stretch: 3.0 * inside, shrink: 2.0 * inside }))
    }

    /// Breaks the paragraph, and makes the room for it first if the workspace has too little.
    fn break_into(&self, shaped: usize, extra: u32, workspace: &mut SearchWorkspace) {
        let width = |line: usize, _from: usize| if line < shaped { 120.0 } else { 200.0 };
        while let Err(full) = self.search(width, shaped, extra, workspace) {
            workspace.reserve(&full);
        }
    }

    fn search(
        &self,
        width: impl FnMut(usize, usize) -> f64,
        shaped: usize,
        extra: u32,
        workspace: &mut SearchWorkspace,
    ) -> Result<(), umbruch_paginate::paragraph::WorkspaceFull> {
        let metrics = |from, to| self.metrics(from, to);
        break_paragraph(&self.opportunities, metrics, width, shaped, LineStart::PARAGRAPH, true, extra, workspace)
    }
}

#[test]
fn a_paragraph_search_in_a_workspace_with_the_room_allocates_nothing() {
    let paragraph = Paragraph::new(120);
    let small = Paragraph::new(15);
    let mut workspace = SearchWorkspace::new();
    // (the first searches make the room)
    paragraph.break_into(2, 2, &mut workspace);
    assert!(workspace.breakings().len() > 1, "the paragraph has breakings for other numbers of lines");

    let count = allocations(|| {
        for (shaped, extra) in [(0, 0), (2, 0), (0, 2), (2, 2), (1, 1)] {
            let width = |line: usize, _from: usize| if line < shaped { 120.0 } else { 200.0 };
            paragraph.search(width, shaped, extra, &mut workspace).expect("the workspace has the room");
        }
        // (and a smaller paragraph in the same room)
        small.search(|_, _| 200.0, 0, 2, &mut workspace).expect("the workspace has the room");
    });
    assert_eq!(count, 0);
}

#[test]
fn a_search_in_a_workspace_without_the_room_says_what_it_needs_and_allocates_nothing() {
    let paragraph = Paragraph::new(40);
    let mut workspace = SearchWorkspace::new();
    let count = allocations(|| {
        assert!(paragraph.search(|_, _| 200.0, 0, 1, &mut workspace).is_err());
    });
    assert_eq!(count, 0);
    // (two tries at most: the second knows the lines of the optimum)
    let mut tries = 0;
    while let Err(full) = paragraph.search(|_, _| 200.0, 0, 1, &mut workspace) {
        workspace.reserve(&full);
        tries += 1;
        assert!(tries <= 2);
    }
    assert!(!workspace.breakings().is_empty());
}
