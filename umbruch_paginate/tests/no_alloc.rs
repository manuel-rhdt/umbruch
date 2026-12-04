//! The crate does not allocate: the layout service gives it the room it works in. These tests
//! count the allocations of the thread that runs them while the crate works.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use std::rc::Rc;

use umbruch_paginate::paragraph::{break_paragraph, BreakOpportunity, GlueTotals, LineStart, SearchWorkspace};
use umbruch_paginate::{
    BoxRef, Cut, FloatSide, GalleyFlow, GalleyService, Kernel, LayoutService, NodeRef, PageSpec, PageTable, ParId,
    ParLine,
};

struct Counting;

thread_local! {
    /// The allocations of the thread while it counts (`None` while it does not).
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
    /// Whether the layout service is answering: what it allocates is not the crate's.
    static IN_SERVICE: Cell<bool> = const { Cell::new(false) };
}

fn note() {
    // (`try_with`: the thread may be ending, and its locals gone)
    if IN_SERVICE.try_with(Cell::get).unwrap_or(true) {
        return;
    }
    let _ = COUNT.try_with(|count| count.set(count.get().map(|count| count + 1)));
}

/// Runs an answer of the layout service, whose allocations are not counted.
fn service<R>(answer: impl FnOnce() -> R) -> R {
    let outer = IN_SERVICE.replace(true);
    let result = answer();
    IN_SERVICE.set(outer);
    result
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

/// A galley whose paragraphs can also be broken into a line fewer (the last two lines in one) and
/// a line more (the first line in two), so that the walk over a page has a label for every way.
struct Ways(GalleyService);

impl Ways {
    fn other_ways(lines: &[ParLine]) -> [Rc<[ParLine]>; 2] {
        let mut fewer = lines.to_vec();
        if fewer.len() > 1 {
            let last = fewer.pop().unwrap();
            let before = fewer.last_mut().unwrap();
            *before = ParLine { extent: before.extent, end: last.end, demerits: 50.0, ..*before };
        }
        let mut more = lines.to_vec();
        if let Some(&first) = lines.first() {
            more[0] = ParLine { extent: first.extent / 2.0, end: Cut(first.end.0 * 1000 + 1), demerits: 30.0, ..first };
            more.insert(1, ParLine { extent: first.extent / 2.0, demerits: 30.0, ..first });
        }
        [fewer.into(), more.into()]
    }
}

impl LayoutService for Ways {
    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f64 {
        service(|| self.0.extent(node, page_inline))
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, page_inline: f32) -> Rc<[ParLine]> {
        service(|| self.0.lines(par, from, page_inline))
    }

    fn variants(&mut self, par: ParId, from: Option<Cut>, page_inline: f32, extra: u32) -> Vec<Rc<[ParLine]>> {
        service(|| {
            let lines = self.0.lines(par, from, page_inline);
            let mut ways = vec![lines.clone()];
            if extra > 0 {
                ways.extend(Self::other_ways(&lines));
            }
            ways
        })
    }

    fn float_extent(&mut self, float: BoxRef, page_inline: f32) -> f64 {
        service(|| self.0.float_extent(float, page_inline))
    }

    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64 {
        service(|| self.0.content_extent(root, inline))
    }

    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        service(|| self.0.extent_in(root, node, inline))
    }

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32) -> Rc<[ParLine]> {
        service(|| self.0.lines_in(root, par, from, inline))
    }
}

#[test]
fn a_walk_over_a_page_with_ways_to_break_its_paragraphs_allocates_nothing_the_second_time() {
    let mut flow = GalleyFlow::new();
    for paragraph in 0..6 {
        flow.paragraph(&[12.0; 5], 2, 2, false);
        if paragraph % 2 == 0 {
            flow.float(25.0 + paragraph as f64, FloatSide::Top);
        }
        flow.content(8.0);
    }
    let (problem, galley) = flow.finish(PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 260.0 }));
    let problem = problem.with_variants(1, 10_000.0);
    let mut ways = Ways(galley);
    let mut kernel = Kernel::new(&problem, &mut ways);
    let start = kernel.first_page();
    // (the first walk makes the room, and the tokens and the lists of the pages)
    let first = kernel.candidates(&start);
    assert!(first.len() > 10, "the page can end in many places");
    assert!(first.iter().any(|fill| fill.choices.0 != 0), "and with other ways to break its paragraphs");
    let expected: Vec<_> = first.iter().map(|fill| (fill.end, fill.used, fill.choices, fill.placed, fill.carry)).collect();
    kernel.recycle_fills(first);

    let mut fills = vec![];
    let count = allocations(|| fills = kernel.candidates(&start));
    let found: Vec<_> = fills.iter().map(|fill| (fill.end, fill.used, fill.choices, fill.placed, fill.carry)).collect();
    assert_eq!(found, expected);
    assert_eq!(count, 0);
}
