//! The crate does not allocate: the layout service gives it the room it works in. These tests
//! count the allocations of the thread that runs them while the crate works.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use std::rc::Rc;

use umbruch_paginate::paragraph::{break_paragraph, BreakOpportunity, GlueTotals, LineStart, SearchWorkspace};
use umbruch_paginate::{
    fill_row, shortest_path_in, BoxRef, BreakKind, CssObjective, Cut, ExactSolver, FloatSide, FootnoteArea, FootnoteCall, FootnotePart,
    FootnotePolicy, GalleyFlow, GalleyService, Kernel, LayoutService, NodeRef, Objective, PageEdge, PageGraph, PageKey, PageRank,
    PageSpec, PageStart, PageTable, ParId, ParLine, PathSearch, Position, Solution, Solver, plan_columns, ColumnFill, ColumnRoom, Columns, Content, FragmentPlan, Numbering,
    BreakLevel, ContainerCut, CutLists, Fragment, LaneCut, Places, Problem, Room, RowFill, Variants, Workspace,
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
        break_paragraph(&self.opportunities, metrics, width, shaped, LineStart::PARAGRAPH, true, extra, umbruch_paginate::paragraph::LineQuality::LeastDemerits, workspace)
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
struct Ways(GalleyService, Vec<Workspace>);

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
    fn take_workspace(&mut self) -> Workspace {
        service(|| self.1.pop().unwrap_or_default())
    }

    fn return_workspace(&mut self, workspace: Workspace) {
        service(|| self.1.push(workspace));
    }

    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f64 {
        service(|| self.0.extent(node, page_inline))
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, page_inline: f32, room: &[umbruch_paginate::PlacedFloat]) -> Rc<[ParLine]> {
        service(|| self.0.lines(par, from, page_inline, room))
    }

    fn variants(
        &mut self,
        par: ParId,
        from: Option<Cut>,
        page_inline: f32,
        room: &[umbruch_paginate::PlacedFloat],
        extra: u32,
    ) -> Vec<Rc<[ParLine]>> {
        service(|| {
            let lines = self.0.lines(par, from, page_inline, room);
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

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[umbruch_paginate::PlacedFloat]) -> Rc<[ParLine]> {
        service(|| self.0.lines_in(root, par, from, inline, room))
    }
}

/// Paragraphs with ways to break them, and floats.
fn book() -> (Problem, Ways) {
    let mut flow = GalleyFlow::new();
    for paragraph in 0..6 {
        flow.paragraph(&[12.0; 5], 2, 2, false);
        if paragraph % 2 == 0 {
            flow.float(25.0 + paragraph as f64, FloatSide::Top);
        }
        flow.content(8.0);
    }
    let (problem, galley) = flow.finish(PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 260.0 }));
    (problem.with_variants(1, 10_000.0), Ways(galley, vec![]))
}

#[test]
fn a_walk_over_a_page_with_ways_to_break_its_paragraphs_allocates_nothing_the_second_time() {
    let (problem, mut ways) = book();
    let mut kernel = Kernel::new(&problem, &mut ways);
    let start = kernel.first_page();
    // (the first walk makes the room, and the tokens and the lists of the pages)
    let first = kernel.candidates(&start);
    assert!(first.len() > 10, "the page can end in many places");
    assert!(first.iter().any(|fill| fill.choices.0 != 0), "and with other ways to break its paragraphs");
    let expected: Vec<_> = first.iter().map(|fill| (fill.end, fill.used, fill.choices, fill.placed, fill.carry)).collect();

    let count = allocations(|| {
        kernel.candidates(&start);
    });
    let found: Vec<_> = kernel.listed().iter().map(|fill| (fill.end, fill.used, fill.choices, fill.placed, fill.carry)).collect();
    assert_eq!(found, expected);
    assert_eq!(count, 0);
}

type Search = PathSearch<PageKey, PageStart, PageEdge, PageRank, <CssObjective as Objective>::Cost>;

/// The cheapest pagination of the problem by a new kernel in the storage of the service, and its
/// pages.
fn solve(problem: &Problem, ways: &mut Ways) -> Vec<PageStart> {
    let mut kernel = Kernel::new(problem, ways);
    let objective = CssObjective::default();
    let mut buffers = kernel.take_search::<Search>();
    let search = buffers.downcast_mut::<Search>().unwrap();
    let found = shortest_path_in(
        &mut PageGraph::new(&mut kernel),
        search,
        objective.zero(),
        &mut |edge: &PageEdge| objective.page_cost(&edge.fill, edge.last),
        &mut |so_far, page, edge| objective.combine(so_far, page, edge.index),
    );
    assert!(found);
    let pages = service(|| search.nodes().to_vec());
    kernel.return_search(buffers);
    pages
}

#[test]
fn a_kernel_in_the_storage_of_an_earlier_one_solves_without_allocating() {
    let (problem, mut ways) = book();
    // (the first kernel makes the room, and gives it back when it is dropped)
    let expected = solve(&problem, &mut ways);
    assert!(expected.len() > 1, "the book has more than one page");
    let mut found = vec![];
    let count = allocations(|| found = solve(&problem, &mut ways));
    assert_eq!(found, expected);
    assert_eq!(count, 0);
}

/// A galley whose paragraphs call for a footnote each, in their second line.
struct Notes(Ways);

impl LayoutService for Notes {
    fn take_workspace(&mut self) -> Workspace {
        self.0.take_workspace()
    }

    fn return_workspace(&mut self, workspace: Workspace) {
        self.0.return_workspace(workspace)
    }

    fn footnote_calls(&self, par: ParId, from: Option<Cut>, to: Option<Cut>) -> Vec<FootnoteCall> {
        let called = from.is_none_or(|from| from.0 < 2) && to.is_none_or(|to| to.0 >= 2);
        service(|| if called { vec![FootnoteCall { note: BoxRef(par.0), policy: FootnotePolicy::Auto }] } else { vec![] })
    }

    fn footnote_part(&mut self, _: BoxRef, _: Position, _: f32, available: f64, force: bool) -> Option<FootnotePart> {
        (available >= 50.0 || force).then_some(FootnotePart { end: None, used: 50.0 })
    }

    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f64 {
        self.0.extent(node, page_inline)
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, page_inline: f32, room: &[umbruch_paginate::PlacedFloat]) -> Rc<[ParLine]> {
        self.0.lines(par, from, page_inline, room)
    }

    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64 {
        self.0.content_extent(root, inline)
    }

    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        self.0.extent_in(root, node, inline)
    }

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[umbruch_paginate::PlacedFloat]) -> Rc<[ParLine]> {
        self.0.lines_in(root, par, from, inline, room)
    }
}

#[test]
fn a_search_with_footnotes_in_the_storage_of_an_earlier_one_allocates_nothing() {
    let mut flow = GalleyFlow::new();
    for _ in 0..20 {
        flow.paragraph(&[12.0; 5], 2, 2, false).break_(BreakKind::Allowed);
    }
    let area = FootnoteArea { inline_size: 300.0, overhead: 5.0, max_content_height: None };
    let pages = PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 260.0 }).with_footnote_area(move |_, _| Some(area));
    let (problem, galley) = flow.finish(pages);
    let mut notes = Notes(Ways(galley, vec![]));
    let mut solution = Solution::default();
    let mut solve = |solution: &mut Solution| {
        ExactSolver::new(CssObjective::default()).solve_into(&mut Kernel::new(&problem, &mut notes), solution);
    };
    solve(&mut solution);
    let expected = solution.clone();
    assert!(expected.pages.len() > 5);
    let count = allocations(|| solve(&mut solution));
    assert_eq!(solution, expected);
    assert_eq!(count, 0);
}

#[test]
fn planning_the_columns_of_a_fragment_again_allocates_nothing() {
    let (problem, mut ways) = book();
    let mut plan = FragmentPlan::default();
    let numbering = Numbering::new(&problem.items, |_| 0);
    let content = Content { items: &problem.items, repeats: &problem.repeats, numbering: &numbering };
    for in_turn in [false, true] {
        // (columns are not filled in turn where there are ways to break the paragraphs to choose from)
        let variants = if in_turn { Variants::default() } else { problem.variants };
        let columns = Columns { count: 3, inline: 300.0, fill: ColumnFill::Balance, in_turn, footnote_area: None };
        let room = |available: f32| ColumnRoom::Fragment { available, fresh: available, bottom: 10.0, page_breaks: true };
        // (a fragment that ends the content and is balanced, and one that does not end it)
        let planned = |ways: &mut Ways, plan: &mut FragmentPlan| {
            let mut ends = vec![];
            for available in [400.0, 150.0] {
                plan_columns(ways, content, columns, None, room(available), variants, plan);
                ends.push((plan.end, plan.height, plan.columns.clone(), plan.choices.clone(), plan.floats.clone()));
            }
            ends
        };
        let expected = planned(&mut ways, &mut plan);
        assert!(expected[0].0.is_none() && expected[1].0.is_some(), "the first fragment ends the content, the second does not");
        let mut count = 0;
        for available in [400.0, 150.0] {
            count += allocations(|| {
                plan_columns(&mut ways, content, columns, None, room(available), variants, &mut plan);
            });
        }
        assert_eq!(planned(&mut ways, &mut plan), expected);
        assert_eq!(count, 0);
    }
}

#[test]
fn a_row_is_filled_in_the_room_of_an_earlier_one_without_allocating() {
    let items = [umbruch_paginate::Item::Box { node: NodeRef(0) }; 40];
    let places = Places::new(&items, |_| 0, |_| unreachable!());
    let (mut lists, mut filled) = (CutLists::default(), RowFill::default());
    // three lanes, whose boxes are 30, 40 and 50 high
    let mut fragments = |lists: &mut CutLists| {
        let mut from = [LaneCut::Start; 3];
        let mut last = None;
        for _ in 0..4 {
            let fill = |lane: usize, from: Option<ContainerCut>| {
                let height = 30.0 + 10.0 * lane as f64;
                let count = (200.0 / height).floor();
                let end = from.map_or(0, |from| from.item) + count as u32;
                Fragment {
                    end: Some(ContainerCut::at_item(end as usize)),
                    used: count * height,
                    end_kind: BreakKind::Allowed,
                    end_level: BreakLevel::Column,
                    floats_left: false,
                    orphan_violation: false,
                    widow_violation: false,
                    avoid_violation: false,
                    footnotes: Default::default(),
                }
            };
            fill_row(&from, Room::page(200.0), fill, &mut filled);
            last = Some(filled.fragment(lists, [&places; 3]));
            from.copy_from_slice(filled.ends());
        }
        last
    };
    // (the first time makes the room, and numbers the lists)
    let expected = fragments(&mut lists);
    let mut found = None;
    assert_eq!(allocations(|| found = fragments(&mut lists)), 0);
    assert_eq!(found, expected);
    assert!(found.unwrap().end.unwrap().lanes.is_some());
}
