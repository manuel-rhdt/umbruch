use crate::paragraph::compute_breakpoints;
use crate::*;
use std::collections::HashMap;

mod column_notes;
mod rows;

const ALLOWED: BreakKind = BreakKind::Allowed;

fn page(block_size: f32) -> PageTable {
    PageTable::uniform(PageSpec {
        inline_size: 300.0,
        block_size,
    })
}

const START: Position = Position::Item(0);

fn cut(item: usize, line: u32) -> Position {
    Position::InParagraph {
        item,
        cut: Cut(line),
    }
}

/// The fills of the page that starts at the position `at`.
fn fills(flow: GalleyFlow, block_size: f32, at: Position) -> Vec<PageFill> {
    let (problem, mut service) = flow.finish(page(block_size));
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = PageStart {
        at: kernel.intern(at),
        index: usize::from(at != START),
        carry: FloatList::NONE,
    };
    kernel.candidates(&start).to_vec()
}

fn used(fills: &[PageFill]) -> Vec<f32> {
    fills.iter().map(|fill| fill.used).collect()
}

#[test]
fn gaps_at_the_edges_of_a_page_are_discarded() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0).gap(5.0).content(10.0).break_(ALLOWED);
    flow.gap(5.0).content(10.0).gap(7.0);
    // the gap in the middle of the page stays, the one in front of the break goes
    assert_eq!(used(&fills(flow.clone(), 100.0, START)), [25.0, 40.0]);
    // the gaps at the start and at the end of the second page go
    assert_eq!(used(&fills(flow, 100.0, Position::Item(4))), [10.0]);
}

#[test]
fn a_box_without_an_extent_does_not_keep_the_gap_in_front_of_it() {
    // the edges of the blocks around the content, which have no padding and no border
    let mut flow = GalleyFlow::new();
    flow.content(10.0).gap(5.0).content(0.0).gap(2.0).content(0.0);
    let last = fills(flow.clone(), 10.0, START);
    assert_eq!(used(&last), [10.0]);
    assert!(!last[0].overflow);
    assert_eq!(last[0].end_margin, 7.0);
    // (a box with an extent, or a break and more content behind them, has the gaps in front of it)
    flow.content(1.0);
    assert_eq!(used(&fills(flow.clone(), 100.0, START)), [18.0]);
    flow.gap(3.0).content(0.0).break_(ALLOWED).content(4.0);
    assert_eq!(used(&fills(flow, 100.0, START)), [18.0, 25.0]);
}

#[test]
fn a_gap_in_front_of_a_break_does_not_count_against_the_page() {
    let mut flow = GalleyFlow::new();
    flow.content(20.0).gap(5.0).break_(ALLOWED).content(20.0);
    let fills = fills(flow, 20.0, START);
    // the second box does not fit, and the end of the document is behind it
    assert_eq!(used(&fills), [20.0]);
    assert!(!fills[0].overflow);
}

#[test]
fn gaps_after_a_forced_break_and_at_the_document_start_are_kept() {
    let mut flow = GalleyFlow::new();
    flow.gap(3.0)
        .content(10.0)
        .break_(BreakKind::Forced)
        .gap(5.0)
        .content(10.0);
    assert_eq!(used(&fills(flow.clone(), 100.0, START)), [13.0]);
    assert_eq!(used(&fills(flow, 100.0, Position::Item(3))), [15.0]);
}

#[test]
fn a_gap_after_a_break_that_is_not_forced_is_discarded_even_if_it_follows_an_avoid() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0)
        .break_(BreakKind::Avoid)
        .gap(5.0)
        .content(10.0);
    assert_eq!(used(&fills(flow, 100.0, Position::Item(2))), [10.0]);
}

fn paragraph(lines: usize, orphans: u32, widows: u32) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    flow.paragraph(&vec![10.0; lines], orphans, widows, false);
    flow
}

#[test]
fn orphans_are_counted_on_the_page_that_ends_in_the_paragraph() {
    // a paragraph of five lines, cut after 1, 2, 3 and 4 lines, and its end
    let fills = fills(paragraph(5, 2, 2), 100.0, START);
    assert_eq!(used(&fills), [10.0, 20.0, 30.0, 40.0, 50.0]);
    let orphans: Vec<_> = fills.iter().map(|fill| fill.orphan_violation).collect();
    assert_eq!(orphans, [true, false, false, false, false]);
    // the start of the paragraph is not a cut: no widow can be left behind
    assert!(fills.iter().all(|fill| !fill.widow_violation));
}

#[test]
fn widows_are_counted_on_the_page_that_starts_in_the_paragraph() {
    // the page that starts in front of the fourth line has two lines of the paragraph left
    let at_3 = fills(paragraph(5, 2, 2), 100.0, cut(0, 3));
    assert_eq!(used(&at_3), [10.0, 20.0]);
    // the fifth line alone ends the paragraph: it is a widow, and the page that ends in front
    // of it has the right number of lines
    let at_4 = fills(paragraph(5, 2, 2), 100.0, cut(0, 4));
    assert!(at_4[0].widow_violation);
    assert!(!at_3[1].widow_violation);
    // a page that starts at the third cut and ends at the next one has one line of the paragraph
    assert!(at_3[0].orphan_violation);
    assert!(at_3[0].widow_violation);
}

#[test]
fn orphans_and_widows_of_other_paragraphs_do_not_interact() {
    let mut flow = GalleyFlow::new();
    flow.paragraph(&[10.0; 5], 2, 2, false).break_(ALLOWED);
    flow.paragraph(&[10.0; 5], 2, 2, false);
    // the first page that starts in front of the second paragraph and ends after its first
    // line is an orphan; the first paragraph, which ends the page before, plays no role
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    // the page that starts in front of the second paragraph (item 2)
    let at = kernel.intern(Position::Item(2));
    let fills = kernel.candidates(&PageStart { at, index: 1, carry: FloatList::NONE }).to_vec();
    assert_eq!(fills.len(), 5);
    assert!(fills[0].orphan_violation);
    assert!(!fills[1].orphan_violation && !fills[1].widow_violation);
    // from the fourth cut of the first paragraph: the lines on this page are the last one
    let at = kernel.intern(cut(0, 4));
    let fills = kernel.candidates(&PageStart { at, index: 1, carry: FloatList::NONE }).to_vec();
    assert!(fills[0].widow_violation);
    assert!(!fills[0].orphan_violation);
}

#[test]
fn cuts_in_a_paragraph_that_avoids_breaks_inside_are_avoid_breaks() {
    let mut flow = GalleyFlow::new();
    flow.paragraph(&[10.0; 3], 1, 1, true);
    let kinds: Vec<_> = fills(flow, 100.0, START)
        .iter()
        .map(|fill| fill.end_kind)
        .collect();
    assert_eq!(kinds, [BreakKind::Avoid, BreakKind::Avoid, ALLOWED]);
}

#[test]
fn an_unbreakable_item_taller_than_the_page_gets_a_page_of_its_own() {
    let mut flow = GalleyFlow::new();
    flow.content(50.0)
        .break_(ALLOWED)
        .content(150.0)
        .break_(ALLOWED)
        .content(50.0);
    let first = fills(flow.clone(), 100.0, START);
    // the second item does not fit: the page stops at the first break
    assert_eq!(used(&first), [50.0]);
    let second = fills(flow.clone(), 100.0, Position::Item(2));
    assert_eq!(used(&second), [150.0]);
    assert!(second[0].overflow);
    // the page after it is a normal page
    let third = fills(flow, 100.0, Position::Item(4));
    assert_eq!(used(&third), [50.0]);
    assert!(!third[0].overflow);
}

#[test]
fn a_page_that_is_too_full_has_the_blank_end_of_the_flow() {
    let mut plain = GalleyFlow::new();
    plain.content(150.0).break_(ALLOWED).content(0.0);
    // (a float, a line beside it, and an empty block below it)
    let mut floats = GalleyFlow::new();
    floats.beside(false, 150.0, 0.0).break_(ALLOWED).content(10.0).break_(ALLOWED).clear().content(0.0);
    for (flow, blank_from) in [(plain, 2), (floats, 7)] {
        let (problem, service) = flow.finish(page(100.0));
        assert!(matches!(problem.items[blank_from - 1], Item::Break { .. }), "{:?}", problem.items);
        for (problem, expected) in [(problem.clone(), 2), (problem.with_blank_end(blank_from), 1)] {
            let mut service = service.clone();
            let mut kernel = Kernel::new(&problem, &mut service);
            let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
            assert_eq!(solution.pages.len(), expected, "{:?}", problem.items);
        }
    }
    // what fits on the page is not too full: more does not go on it
    let mut flow = GalleyFlow::new();
    flow.content(90.0).break_(ALLOWED).content(150.0).break_(ALLOWED).content(0.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let problem = problem.with_blank_end(4);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut Kernel::new(&problem, &mut service));
    assert_eq!(solution.pages.len(), 2);
}

#[test]
fn an_overflowing_end_of_the_document_is_listed_when_nothing_else_is() {
    let mut flow = GalleyFlow::new();
    flow.content(150.0);
    let fills = fills(flow, 100.0, START);
    assert_eq!(fills.len(), 1);
    assert!(fills[0].overflow);
}

#[test]
fn forced_breaks_end_the_list_of_candidates() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0)
        .break_(BreakKind::Forced)
        .content(10.0)
        .break_(ALLOWED)
        .content(10.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let first = kernel.first_page();
    assert_eq!(used(&kernel.candidates(&first).to_vec()), [10.0]);
}

#[test]
fn the_cost_of_a_page_follows_the_css_objective() {
    let spec = PageSpec {
        inline_size: 0.0,
        block_size: 100.0,
    };
    let fill = PageFill {
        end: BreakToken(1),
        spec,
        kind: PageKind::Right,
        index: 0,
        used: 90.0,
        room_beside: 0.0,
        end_kind: ALLOWED,
        orphan_violation: false,
        widow_violation: false,
        overflow: false,
        passed_breaks: 0,
        floats_left: false,
        hyphen_end: crate::HyphenLimit::None,
        hyphen_extent: 0.0,
        line_demerits: 0.0,
        line_extent: 0.0,
        choices: ChoiceId::NONE,
        floats_used: 0.0,
        footnote_policy_violations: 0,
        footnote_start_delay: 0,
        footnote_penalty: 0,
        end_margin: 0.0,
        repeated: 0.0,
        placed: FloatList::NONE,
        carry: FloatList::NONE,
    };
    let css = CssObjective::default();
    // 10 px are left on the page
    let slack = CssCost {
        pages: 1,
        slack: CssCost::slack_of(10.0),
        ..CssCost::default()
    };
    assert_eq!(slack.slack, 640 * 640 * 640);
    assert_eq!(css.page_cost(&fill, false), Some(slack));
    assert_eq!(css.page_cost(&fill, true), Some(CssCost { pages: 1, ..CssCost::default() }));
    let avoid = PageFill {
        end_kind: BreakKind::Avoid,
        ..fill
    };
    assert_eq!(
        css.page_cost(&avoid, false),
        Some(CssCost {
            avoided_breaks: 1,
            ..slack
        })
    );
    let widow = PageFill {
        widow_violation: true,
        orphan_violation: true,
        ..fill
    };
    assert_eq!(
        css.page_cost(&widow, false),
        Some(CssCost {
            orphans_and_widows: 1,
            ..slack
        })
    );
    // how empty a page is does not matter where it ends at a forced break
    let forced = PageFill {
        end_kind: BreakKind::Forced,
        ..fill
    };
    assert_eq!(css.page_cost(&forced, true), Some(CssCost { pages: 1, ..CssCost::default() }));
    assert_eq!(css.page_cost(&forced, false), Some(CssCost { pages: 1, ..CssCost::default() }));
    let overflow = PageFill {
        overflow: true,
        used: 150.0,
        end_kind: BreakKind::Avoid,
        ..fill
    };
    assert_eq!(
        css.page_cost(&overflow, false),
        Some(CssCost {
            overflows: 1,
            pages: 1,
            ..CssCost::default()
        })
    );
}

#[test]
fn starting_a_footnote_one_page_late_costs_more_than_an_extra_page() {
    let extra_page = CssCost { pages: 2, ..CssCost::default() };
    let late_note = CssCost { pages: 1, footnote_start_delay: 1, ..CssCost::default() };
    assert!(late_note > extra_page);
}

#[test]
fn a_cost_is_compared_by_its_fields_in_the_order_of_their_priority() {
    // a page that does not fit is worse than any number of avoided breaks, which are worse than
    // any number of widows, which are worse than any amount of empty pages
    let cost = |overflows, avoided_breaks, orphans_and_widows, slack: u128| CssCost {
        overflows,
        avoided_breaks,
        orphans_and_widows,
        pages: 0,
        footnote_policy_violations: 0,
        footnote_start_delay: 0,
        footnotes: 0,
        slack,
        goes_on: 0,
    };
    assert!(cost(1, 0, 0, 0) > cost(0, 1000, 1000, u128::MAX / 2));
    assert!(cost(0, 1, 0, 0) > cost(0, 0, 1000, u128::MAX / 2));
    assert!(cost(0, 0, 1, 0) > cost(0, 0, 0, u128::MAX / 2));
    assert!(cost(0, 0, 0, 2) > cost(0, 0, 0, 1));
    // a page more is worse than any amount of room on the pages, and better than a widow
    let pages = |pages, slack| CssCost { pages, ..cost(0, 0, 0, slack) };
    assert!(pages(2, 0) > pages(1, u128::MAX / 2));
    assert!(cost(0, 0, 1, 0) > pages(1000, u128::MAX / 2));
    // rounding errors of single precision positions do not make costs differ
    assert_eq!(CssCost::slack_of(20.8), CssCost::slack_of(20.800_04));
    // the sum adds the fields
    assert_eq!(cost(1, 2, 3, 4).plus(&cost(1, 1, 1, 1)), cost(2, 3, 4, 5));
}

fn solve(flow: GalleyFlow, block_size: f32) -> (Vec<Position>, Vec<PageFill>) {
    let (problem, mut service) = flow.finish(page(block_size));
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let pages = kernel
        .realize(&solution)
        .expect("the solution of the exact solver is valid");
    (
        solution
            .pages
            .iter()
            .map(|start| kernel.position(start.at))
            .collect(),
        pages,
    )
}

#[test]
fn a_walk_and_the_labels_that_it_expanded_are_counted() {
    let mut flow = GalleyFlow::new();
    flow.content(20.0).paragraph(&[10.0, 10.0], 1, 1, false).content(20.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    assert_eq!(kernel.walk_stats(), WalkStats::default(), "a kernel that has not walked did nothing");
    let start = PageStart { at: kernel.intern(START), index: 0, carry: FloatList::NONE };

    let before = kernel.walk_stats();
    kernel.candidates(&start);
    let after = kernel.walk_stats();
    assert_eq!(after.since(&before).walks, 1, "a call of `candidates` is one walk");
    assert!(after.labels > 0, "the walk expands the ways of the paragraph in it");
    assert_eq!(after.since(&after), WalkStats::default(), "the work after `after` is none");
}

#[test]
fn the_counts_cover_a_whole_solve_and_do_not_change_it() {
    let mut flow = GalleyFlow::new();
    flow.content(20.0).paragraph(&[10.0, 10.0, 10.0], 1, 1, false).break_(ALLOWED).content(20.0);
    let (problem, mut service) = flow.finish(page(50.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let stats = kernel.walk_stats();
    assert!(stats.walks > 1, "a document of more than one page is more than one walk");
    assert!(stats.labels > 0, "the paragraphs of the document are walked for labels");
    assert!(kernel.realize(&solution).is_ok(), "the counters do not touch the solution");
}

#[test]
fn the_exact_solver_fills_pages_and_avoids_avoid_breaks() {
    let mut flow = GalleyFlow::new();
    flow.content(50.0)
        .break_(BreakKind::Avoid)
        .content(40.0)
        .break_(ALLOWED)
        .content(40.0);
    // [50 40] [40] costs 10^3; [50] [40 40] costs 50^3 and an avoid break
    let (starts, pages) = solve(flow, 100.0);
    assert_eq!(starts, [START, Position::Item(4)]);
    assert_eq!(used(&pages), [90.0, 40.0]);
}

#[test]
fn the_exact_solver_takes_forced_breaks() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0)
        .break_(BreakKind::Forced)
        .content(10.0)
        .break_(ALLOWED)
        .content(10.0);
    let (starts, _) = solve(flow, 100.0);
    assert_eq!(starts, [START, Position::Item(2)]);
}

#[test]
fn the_exact_solver_keeps_the_widows_of_a_paragraph() {
    // five lines on pages of three: [3] [2] has no violation, [4] [1] a widow
    let (starts, pages) = solve(paragraph(5, 2, 2), 40.0);
    assert_eq!(starts, [START, cut(0, 3)]);
    assert!(
        pages
            .iter()
            .all(|fill| !fill.orphan_violation && !fill.widow_violation)
    );
    // the cut after the second line is as good as the one after the third on pages of two
    // lines, and the better filled first page wins
    let (starts, _) = solve(paragraph(5, 2, 2), 30.0);
    assert_eq!(starts, [START, cut(0, 3)]);
}

#[test]
fn the_exact_solver_gives_an_overflowing_item_its_own_page() {
    let mut flow = GalleyFlow::new();
    flow.content(50.0)
        .break_(ALLOWED)
        .content(150.0)
        .break_(ALLOWED)
        .content(50.0);
    let (starts, pages) = solve(flow, 100.0);
    assert_eq!(starts, [START, Position::Item(2), Position::Item(4)]);
    assert!(pages[1].overflow);
}

#[test]
fn an_empty_document_has_one_page_that_realizes() {
    let (starts, pages) = solve(GalleyFlow::new(), 100.0);
    assert_eq!(starts, [START]);
    assert!(pages.is_empty());
}

#[test]
fn realize_rejects_what_is_not_a_page_sequence() {
    let mut flow = GalleyFlow::new();
    flow.content(60.0)
        .break_(ALLOWED)
        .content(60.0)
        .break_(ALLOWED)
        .content(60.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let mut solution = |pages: &[usize]| Solution {
        choices: vec![],
        pages: pages
            .iter()
            .enumerate()
            .map(|(index, &item)| PageStart {
                at: kernel.intern(Position::Item(item)),
                index,
                carry: FloatList::NONE,
            })
            .collect(),
    };
    let (ok, from_second, two_at_once, backwards) = (
        solution(&[0, 2, 4]),
        solution(&[2, 4]),
        solution(&[0, 4]),
        solution(&[0, 2, 2]),
    );
    assert!(kernel.realize(&ok).is_ok());
    // not from the start
    assert_eq!(kernel.realize(&from_second), Err(Invalid::FirstPage));
    // two items do not fit on a page
    assert_eq!(
        kernel.realize(&two_at_once),
        Err(Invalid::NotACandidate { page: 0 })
    );
    // going backwards
    assert_eq!(
        kernel.realize(&backwards),
        Err(Invalid::NotACandidate { page: 1 })
    );
    assert_eq!(
        kernel.realize(&Solution::new(vec![])),
        Err(Invalid::FirstPage)
    );
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }
}

/// The break points of the paginator that the exact solver replaces, as they were handed to
/// `compute_breakpoints`.
struct Reference {
    advance: Vec<f32>,
    forced: Vec<bool>,
    avoid: Vec<bool>,
    /// (paragraph, lines in front of the break, total, orphans, widows)
    in_lines: Vec<Option<(usize, usize, usize, usize, usize)>>,
    heights: Vec<f32>,
}

fn reference_violation(reference: &Reference, from: usize, to: usize) -> bool {
    if let Some(end) = reference.in_lines[to] {
        let start = reference.in_lines[from]
            .filter(|start| start.0 == end.0)
            .map_or(0, |start| start.1);
        if end.1 - start < end.3 {
            return true;
        }
    }
    if let Some(start) = reference.in_lines[from] {
        let end = reference.in_lines[to]
            .filter(|end| end.0 == start.0)
            .map_or(start.2, |end| end.1);
        if end - start.1 < start.4 {
            return true;
        }
    }
    false
}

fn reference_solution(reference: &Reference) -> Vec<usize> {
    let count = reference.advance.len();
    let last = count - 1;
    let mut sequence = compute_breakpoints(count, &mut |from, to| {
        // a page does not span a forced break
        if reference.forced[from + 1..to].iter().any(|&forced| forced) {
            return f64::INFINITY;
        }
        let height = reference.advance[to] - reference.advance[from];
        let content = reference.heights[from];
        if height > content {
            // (The paginator had 1e30 here. A sum with it has no digits left for any cost below
            // 1e14, so every pagination of a flow with such a page cost the same and the earliest
            // one won, whatever it broke. The typed cost compares the rest, so the reference has
            // a cost that leaves room for them.)
            if to == from + 1 { 1e18 } else { f64::INFINITY }
        } else {
            let mut cost = if reference.forced[to] {
                -1e15
            } else if to == last {
                0.0
            } else {
                (content as f64 - height as f64).powi(3)
            };
            if reference.avoid[to] {
                cost += 1e12;
            }
            if reference_violation(reference, from, to) {
                cost += 1e11;
            }
            // (a page costs more than all the room that the pages can have left, and less than
            // a violation)
            cost + 1e8
        }
    });
    assert_eq!(sequence.pop(), Some(last));
    sequence
}

/// A flow of boxes, paragraphs and breaks that has many ties, with the break points that the
/// old paginator would have found in it.
fn random_problem(rng: &mut Rng) -> (Problem, GalleyService, Reference, Vec<Position>) {
    let mut flow = GalleyFlow::new();
    let mut advance = vec![0.0f32];
    let mut y = 0.0;
    let mut forced = vec![false];
    let mut avoid = vec![false];
    let mut in_lines = vec![None];
    // the number of lines of the paragraphs
    let mut line_counts: HashMap<usize, u32> = HashMap::new();
    let elements = 2 + rng.next(14);
    for element in 0..elements {
        let extent = |rng: &mut Rng| 10.0 * rng.next(5) as f64;
        match rng.next(4) {
            0 | 1 => {
                let e = extent(rng);
                flow.content(e);
                y += e;
            }
            2 => {
                let lines = 2 + rng.next(6) as usize;
                let heights: Vec<f64> = (0..lines)
                    .map(|_| 10.0 * (1 + rng.next(2)) as f64)
                    .collect();
                let (orphans, widows) = (1 + rng.next(3) as u32, 1 + rng.next(3) as u32);
                let avoid_inside = rng.next(4) == 0;
                let id = flow.len();
                line_counts.insert(id, lines as u32);
                flow.paragraph(&heights, orphans, widows, avoid_inside);
                for (line, h) in heights.iter().enumerate() {
                    y += h;
                    if line + 1 < lines {
                        advance.push(y as f32);
                        forced.push(false);
                        avoid.push(avoid_inside);
                        in_lines.push(Some((
                            id,
                            line + 1,
                            lines,
                            orphans as usize,
                            widows as usize,
                        )));
                    }
                }
            }
            _ => {
                // a break is only a break between two items
                if flow.is_empty() || element + 1 == elements {
                    continue;
                }
                let kind = match rng.next(6) {
                    0 => BreakKind::Forced,
                    1 | 2 => BreakKind::Avoid,
                    _ => ALLOWED,
                };
                flow.break_(kind);
                advance.push(y as f32);
                forced.push(kind.is_forced());
                avoid.push(kind == BreakKind::Avoid);
                in_lines.push(None);
            }
        }
    }
    advance.push(y as f32);
    forced.push(false);
    avoid.push(false);
    in_lines.push(None);
    // a trailing break is the end of the document, not a place to break
    if matches!(
        flow.clone().finish(page(0.0)).0.items.last(),
        Some(Item::Break { .. })
    ) {
        advance.remove(advance.len() - 2);
        forced.remove(forced.len() - 2);
        avoid.remove(avoid.len() - 2);
        in_lines.remove(in_lines.len() - 2);
    }
    let count = advance.len();
    let heights: Vec<f32> = (0..count)
        .map(|_| [60.0, 80.0, 100.0][rng.next(3) as usize])
        .collect();
    let (problem, service) = flow.finish(page(0.0));
    if problem.items.is_empty() {
        return random_problem(rng);
    }
    // the places where a page can start, in the order of the flow
    let mut positions = vec![Position::Item(0)];
    for (item, entry) in problem.items.iter().enumerate() {
        match entry {
            Item::Break { .. } if item + 1 < problem.items.len() => {
                positions.push(Position::Item(item + 1))
            }
            Item::Paragraph { .. } => {
                for line in 1..line_counts[&item] {
                    positions.push(cut(item, line));
                }
            }
            _ => {}
        }
    }
    positions.push(Position::Item(problem.items.len()));
    (
        problem,
        service,
        Reference {
            advance,
            forced,
            avoid,
            in_lines,
            heights,
        },
        positions,
    )
}

#[test]
fn the_exact_solver_chooses_what_the_least_weight_subsequence_chose() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for _ in 0..3000 {
        let (mut problem, mut service, reference, positions) = random_problem(&mut rng);
        assert_eq!(positions.len(), reference.advance.len());
        let specs: HashMap<Position, f32> = positions
            .iter()
            .copied()
            .zip(reference.heights.iter().copied())
            .collect();
        problem.pages = PageTable::new(false, move |position, _| PageSpec {
            inline_size: 0.0,
            block_size: specs[&position],
        })
        .left_right_differ(false);
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        let chosen: Vec<usize> = solution
            .pages
            .iter()
            .map(|start| {
                let position = kernel.position(start.at);
                positions.iter().position(|&other| other == position).unwrap()
            })
            .collect();
        assert_eq!(
            chosen,
            reference_solution(&reference),
            "{:?}",
            problem.items
        );
        assert!(kernel.realize(&solution).is_ok());
        *counts.entry(chosen.len()).or_default() += 1;
    }
    // the test is only worth something if it paginates into many pages
    assert!(counts.keys().any(|&pages| pages >= 4), "{counts:?}");
}

#[test]
fn a_break_to_a_right_page_leaves_a_left_page_empty() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0)
        .break_(BreakKind::ForcedRight)
        .content(10.0)
        .break_(BreakKind::ForcedLeft)
        .content(10.0)
        .break_(BreakKind::ForcedLeft)
        .content(10.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let numbers: Vec<_> = solution.pages.iter().map(|start| start.index).collect();
    // the first page is a right page, the second is left and empty, the third is right and
    // has the content; the next page is left; the fifth is right, so the sixth is the one
    assert_eq!(numbers, [0, 2, 3, 5]);
    assert!(kernel.realize(&solution).is_ok());
    // a solution that does not leave the page empty is not valid
    let wrong = Solution {
        choices: vec![],
        pages: solution
            .pages
            .iter()
            .enumerate()
            .map(|(index, start)| PageStart { index, ..*start })
            .collect(),
    };
    assert_eq!(kernel.realize(&wrong), Err(Invalid::NotACandidate { page: 0 }));
}

#[test]
fn the_pages_of_a_right_to_left_document_start_on_the_left() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0)
        .break_(BreakKind::ForcedLeft)
        .content(10.0);
    let (mut problem, mut service) = flow.finish(page(100.0));
    problem.pages.rtl = true;
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    // the first page is a left page, so the second is a right page, and the third a left page
    let numbers: Vec<_> = solution.pages.iter().map(|start| start.index).collect();
    assert_eq!(numbers, [0, 2]);
}

#[test]
fn the_geometry_of_a_page_follows_its_kind() {
    // right pages hold two boxes, left pages one
    let table = PageTable::new(false, |_, kind| PageSpec {
        inline_size: 100.0,
        block_size: if kind == PageKind::Left { 45.0 } else { 100.0 },
    });
    let mut flow = GalleyFlow::new();
    for _ in 0..5 {
        flow.content(40.0).break_(ALLOWED);
    }
    flow.content(40.0);
    let (problem, mut service) = flow.finish(table);
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let pages = kernel.realize(&solution).unwrap();
    let kinds: Vec<_> = pages.iter().map(|fill| fill.kind).collect();
    assert_eq!(
        kinds,
        [PageKind::First, PageKind::Left, PageKind::Right, PageKind::Left]
    );
    assert_eq!(used(&pages), [80.0, 40.0, 80.0, 40.0]);
}

/// A paragraph of 80 characters. A line has as many characters as fit the inline size of the
/// page: one for every 10 units. A cut is the number of the character that the next line starts
/// with, so a page that continues the paragraph breaks the rest of it for its own width.
struct Characters;

impl LayoutService for Characters {
    fn extent(&mut self, _: NodeRef, _: f32) -> f64 {
        0.0
    }

    fn lines(&mut self, _: ParId, from: Option<Cut>, page_inline: f32, _: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        let per_line = (page_inline / 10.0) as u32;
        let mut lines = vec![];
        let mut at = from.map_or(0, |cut| cut.0);
        while at < 80 {
            at = (at + per_line).min(80);
            lines.push(ParLine {
                hyphen_limit: crate::HyphenLimit::None,
                demerits: 0.0,
                badness: 0.0,
                extent: 10.0,
                end: Cut(at),
            });
        }
        lines.into()
    }

    // (the paragraph does not have subtrees)
    fn content_extent(&mut self, _: BoxRef, _: f32) -> f64 {
        0.0
    }

    fn extent_in(&mut self, _: BoxRef, _: NodeRef, _: f32) -> f64 {
        0.0
    }

    fn lines_in(&mut self, _: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        self.lines(par, from, inline, room)
    }
}

#[test]
fn a_paragraph_is_cut_for_the_width_of_each_page() {
    let items = vec![Item::Paragraph {
        id: ParId(0),
        orphans: 1,
        widows: 1,
        avoid_inside: false,
    }];
    // the first page is 80 wide and 40 high: four lines of eight characters. The other pages are
    // 40 wide: four lines of four characters.
    let table = PageTable::new(false, |_, kind| PageSpec {
        inline_size: if kind == PageKind::First { 80.0 } else { 40.0 },
        block_size: 40.0,
    });
    let problem = Problem::new(table, items);
    let mut service = Characters;
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let cuts: Vec<_> = solution
        .pages
        .iter()
        .map(|start| kernel.position(start.at))
        .collect();
    // 32 characters on the first page, then 16 on each of the three others
    assert_eq!(cuts, [START, cut(0, 32), cut(0, 48), cut(0, 64)]);
    let pages = kernel.realize(&solution).unwrap();
    assert_eq!(used(&pages), [40.0; 4]);
    assert!(pages.iter().all(|fill| !fill.overflow));
}

/// The columns of a flow that is balanced in `columns` columns that can hold `block_size`, as
/// the content of every column.
fn balanced(flow: GalleyFlow, columns: usize, block_size: f32) -> Vec<f32> {
    let (problem, mut service) = flow.finish(page(block_size));
    let problem = problem.with_level(BreakLevel::Column).with_page_limit(columns);
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = balance(&mut kernel);
    let pages = kernel.realize(&solution).expect("the solution of balancing is valid");
    used(&pages)
}

fn items(count: usize) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    for index in 0..count {
        if index > 0 {
            flow.break_at(ALLOWED, BreakLevel::Column);
        }
        flow.content(20.0);
    }
    flow
}

#[test]
fn a_break_of_the_other_level_is_no_break() {
    let flow = |level| {
        let mut flow = GalleyFlow::new();
        flow.content(10.0)
            .break_at(BreakKind::Forced, level)
            .content(10.0)
            .break_at(BreakKind::Avoid, level)
            .content(10.0);
        flow
    };
    let used_of = |flow: GalleyFlow, level| {
        let (problem, mut service) = flow.finish(page(100.0));
        let problem = problem.with_level(level);
        let mut kernel = Kernel::new(&problem, &mut service);
        let first = kernel.first_page();
        used(&kernel.candidates(&first).to_vec())
    };
    // on pages, a forced page break ends the page, and nothing else is possible
    assert_eq!(used_of(flow(BreakLevel::Page), BreakLevel::Page), [10.0]);
    // a column break is no break on a page: the avoid break is a break that can be taken, and so
    // is the one that was forced
    assert_eq!(used_of(flow(BreakLevel::Column), BreakLevel::Page), [10.0, 20.0, 30.0]);
    // in columns it is the other way round
    assert_eq!(used_of(flow(BreakLevel::Column), BreakLevel::Column), [10.0]);
    assert_eq!(used_of(flow(BreakLevel::Page), BreakLevel::Column), [10.0, 20.0, 30.0]);
    // an avoid break of the other level is not avoided
    let (problem, mut service) = flow(BreakLevel::Column).finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let first = kernel.first_page();
    let ends: Vec<BreakKind> = kernel.candidates(&first).to_vec().iter().map(|fill| fill.end_kind).collect();
    assert!(ends.iter().all(|kind| *kind == BreakKind::Allowed), "{ends:?}");
}

#[test]
fn the_last_page_that_there_can_be_takes_the_rest() {
    // ten boxes of 20 on pages that hold 60, but there are two pages at most
    let (problem, mut service) = items(10).finish(page(60.0));
    let problem = problem.with_page_limit(2);
    let mut kernel = Kernel::new(&problem, &mut service);
    let first = kernel.first_page();
    // the first page ends after one, two or three boxes
    assert_eq!(used(&kernel.candidates(&first).to_vec()), [20.0, 40.0, 60.0]);
    let fill = kernel.candidates(&first).to_vec()[2];
    let second = kernel.next_page(&first, &fill).unwrap();
    // the second takes the rest, and does not fit: 140 for 7 boxes with the break in between
    let fills = kernel.candidates(&second).to_vec();
    assert_eq!(used(&fills), [140.0]);
    assert!(fills[0].overflow);
    assert!(kernel.is_end(fills[0].end));
}

#[test]
fn balanced_columns_are_as_low_as_they_can_be_and_the_first_ones_are_the_fullest() {
    assert_eq!(balanced(items(6), 3, 1000.0), [40.0, 40.0, 40.0]);
    assert_eq!(balanced(items(5), 2, 1000.0), [60.0, 40.0]);
    // 5 boxes in three columns: two, two and one
    assert_eq!(balanced(items(5), 3, 1000.0), [40.0, 40.0, 20.0]);
    // there are more columns than boxes
    assert_eq!(balanced(items(2), 3, 1000.0), [20.0, 20.0]);
    assert_eq!(balanced(items(1), 2, 1000.0), [20.0]);
    // one column
    assert_eq!(balanced(items(3), 1, 1000.0), [60.0]);
}

#[test]
fn balanced_columns_are_within_the_height_that_there_is() {
    // six boxes in a height of 100: three and three
    assert_eq!(balanced(items(6), 2, 100.0), [60.0, 60.0]);
    // ten boxes in two columns of 60: the first is as full as it can be, and the last overflows
    let (problem, mut service) = items(10).finish(page(60.0));
    let problem = problem.with_level(BreakLevel::Column).with_page_limit(2);
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = balance(&mut kernel);
    let pages = kernel.realize(&solution).unwrap();
    assert_eq!(used(&pages), [60.0, 140.0]);
    assert_eq!([pages[0].overflow, pages[1].overflow], [false, true]);
}

#[test]
fn balanced_columns_respect_forced_breaks_and_break_where_they_are_allowed_to() {
    // a forced column break after the first of five boxes leaves the balance nothing to choose
    let mut flow = GalleyFlow::new();
    flow.content(20.0).break_at(BreakKind::Forced, BreakLevel::Column);
    for index in 0..4 {
        if index > 0 {
            flow.break_at(ALLOWED, BreakLevel::Column);
        }
        flow.content(20.0);
    }
    assert_eq!(balanced(flow, 2, 1000.0), [20.0, 80.0]);

    // A (20) B (20) C (40, unbreakable) D (20) in two columns: [A, B] and [C, D]
    let mut flow = GalleyFlow::new();
    flow.content(20.0)
        .break_at(ALLOWED, BreakLevel::Column)
        .content(20.0)
        .break_at(ALLOWED, BreakLevel::Column)
        .content(40.0)
        .break_at(ALLOWED, BreakLevel::Column)
        .content(20.0);
    assert_eq!(balanced(flow, 2, 1000.0), [40.0, 60.0]);

    // the break after the second of four boxes is to be avoided: three and one
    let mut flow = GalleyFlow::new();
    flow.content(20.0)
        .break_at(ALLOWED, BreakLevel::Column)
        .content(20.0)
        .break_at(BreakKind::Avoid, BreakLevel::Column)
        .content(20.0)
        .break_at(ALLOWED, BreakLevel::Column)
        .content(20.0);
    assert_eq!(balanced(flow, 2, 1000.0), [60.0, 20.0]);
}

#[test]
fn balanced_columns_cut_a_paragraph_where_the_widows_allow_it() {
    // A paragraph of 7 lines of 10 in two columns, at least 2 lines at each end: 4 and 3
    let mut flow = GalleyFlow::new();
    flow.paragraph(&[10.0; 7], 2, 2, false);
    assert_eq!(balanced(flow, 2, 1000.0), [40.0, 30.0]);
    // 3 lines with orphans and widows of 2 cannot be cut: they stay in one column
    let mut flow = GalleyFlow::new();
    flow.paragraph(&[10.0; 3], 2, 2, false);
    assert_eq!(balanced(flow, 2, 1000.0), [30.0]);
}

/// An objective that takes the maximum of the costs of the pages, which is the cost of a page.
struct Tallest;

impl Objective for Tallest {
    type Cost = f64;

    fn zero(&self) -> f64 {
        0.0
    }

    fn page_cost(&self, fill: &PageFill, _is_last: bool) -> Option<f64> {
        Some(fill.used as f64)
    }

    fn combine(&self, so_far: &f64, page: &f64, _index: usize) -> f64 {
        so_far.max(*page)
    }
}

#[test]
fn the_exact_solver_minimises_what_the_objective_combines() {
    // the sum of the heights is the same for any pagination of these boxes in two pages, and
    // the sum of the squares is least where they are the same height: the objective takes the
    // maximum, which is the same
    let mut flow = GalleyFlow::new();
    flow.content(30.0)
        .break_(ALLOWED)
        .content(30.0)
        .break_(ALLOWED)
        .content(30.0)
        .break_(ALLOWED)
        .content(30.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let problem = problem.with_page_limit(2);
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(Tallest).solve(&mut kernel);
    let pages = kernel.realize(&solution).unwrap();
    assert_eq!(used(&pages), [60.0, 60.0]);
    // with the sum, which is what pages are made of, the fullest pages win
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let pages = kernel.realize(&solution).unwrap();
    assert_eq!(used(&pages), [90.0, 30.0]);
}

// Containers that are split over pages.

/// A container of `count` boxes of 20 in `columns` columns, as the content of a flow.
fn container(count: usize, columns: usize, fill: ColumnFill) -> GalleyFlow {
    let mut inner = items(count);
    // the container is one box in the flow of the page
    let mut flow = GalleyFlow::new();
    flow.container(std::mem::take(&mut inner), columns, fill, (0.0, 0.0));
    flow
}

/// The pages of a flow of the exact solver: where each one starts, and what it holds.
fn container_pages(flow: GalleyFlow, block_size: f32) -> (Vec<Position>, Vec<PageFill>) {
    solve(flow, block_size)
}

fn in_container(item: usize, inner: usize) -> Position {
    Position::InContainer { item, cut: ContainerCut::at_item(inner) }
}

#[test]
fn a_container_that_fits_is_one_fragment_with_balanced_columns() {
    let (pages, fills) = container_pages(container(5, 2, ColumnFill::Balance), 100.0);
    assert_eq!(pages, [START]);
    // three boxes and two (the breaks between the boxes are items, too)
    assert_eq!(used(&fills), [60.0]);
    // filled in turn, the columns are the ones of the page
    let (pages, fills) = container_pages(container(5, 2, ColumnFill::Auto), 100.0);
    assert_eq!(pages, [START]);
    assert_eq!(used(&fills), [100.0]);
}

#[test]
fn a_container_that_does_not_fit_has_a_fragment_on_every_page() {
    // 25 boxes in two columns of five: two full fragments, then five boxes balanced as 3 and 2
    let (pages, fills) = container_pages(container(25, 2, ColumnFill::Balance), 100.0);
    assert_eq!(used(&fills), [100.0, 100.0, 60.0]);
    // the container is one item, and a fragment starts inside it, in front of its eleventh and
    // twenty-first box (the breaks are items, too: the box number n is the item 2 * n)
    assert_eq!(pages, [START, in_container(0, 20), in_container(0, 40)]);
    let (_, fills) = container_pages(container(25, 2, ColumnFill::Auto), 100.0);
    assert_eq!(used(&fills), [100.0, 100.0, 100.0]);
}

#[test]
fn only_the_last_fragment_is_balanced_unless_all_of_them_are() {
    // a forced break of the page level after the sixth box: the first fragment has six boxes
    let content = |fill| {
        let mut inner = items(6);
        inner.break_at(BreakKind::Forced, BreakLevel::Page);
        inner.content(20.0);
        let mut flow = GalleyFlow::new();
        flow.container(inner, 2, fill, (0.0, 0.0));
        flow
    };
    // (the sixth box is in the first column of five and the second: not balanced)
    let (_, fills) = container_pages(content(ColumnFill::Balance), 100.0);
    assert_eq!(used(&fills), [100.0, 20.0]);
    assert_eq!(fills[0].end_kind, BreakKind::Forced);
    let (_, fills) = container_pages(content(ColumnFill::BalanceAll), 100.0);
    assert_eq!(used(&fills), [60.0, 20.0]);
    assert_eq!(fills[0].end_kind, BreakKind::Forced);
}

/// The fragments of a container with an edge of `bottom` at its end, for which `available` is available
/// on every page. Balanced columns do not overflow where columns that are filled in turn do not.
fn fragments_of(inner: GalleyFlow, count: usize, fill: ColumnFill, available: f32, bottom: f32) -> Vec<FragmentPlan> {
    let (problem, mut service) = inner.finish(page(available));
    let numbering = Numbering::new(&problem.items, |container| service.numbering(container).len());
    let content = Content { items: &problem.items, repeats: &[], numbering: &numbering };
    let room = ColumnRoom::Fragment { available, fresh: available, bottom, page_breaks: true };
    let columns = Columns { count, inline: 300.0, fill, in_turn: false, footnote_area: None };
    let mut plans = vec![];
    let mut from = None;
    loop {
        let mut plan = FragmentPlan::default();
        plan_columns(&mut service, content, columns, from, room, Variants::default(), &mut plan);
        let mut filled = FragmentPlan::default();
        plan_columns(&mut service, content, Columns { fill: ColumnFill::Auto, ..columns }, from, room, Variants::default(), &mut filled);
        assert!(!plan.overflow || filled.overflow, "{count} columns, {fill:?}, {from:?}, {:?}\n{plan:?}\n{filled:?}", problem.items);
        let end = plan.end;
        let height = if end.is_none() { available - bottom } else { available };
        assert!(plan.overflow || plan.height <= height, "{count} columns, {fill:?}, {from:?}, {:?}\n{plan:?}", problem.items);
        plans.push(plan);
        if end.is_none() {
            return plans;
        }
        assert!(end != from && plans.len() < 100, "the container does not go on: {from:?} {:?}", problem.items);
        from = end;
    }
}

fn floats_in(plan: &FragmentPlan) -> usize {
    plan.floats.iter().map(<[_]>::len).sum()
}

/// Columns that only have floats end where they start, which is behind the page break in front of them,
/// and that is not where their fragment ends.
#[test]
fn floats_that_wait_at_a_forced_page_break_go_on_in_the_next_fragment() {
    for fill in [ColumnFill::BalanceAll, ColumnFill::Balance, ColumnFill::Auto] {
        let mut inner = items(3);
        for _ in 0..4 {
            inner.float(70.0, FloatSide::Top);
        }
        inner.break_at(BreakKind::Forced, BreakLevel::Page).content(20.0);
        let plans = fragments_of(inner, 2, fill, 100.0, 0.0);
        assert_eq!(plans.iter().map(floats_in).sum::<usize>(), 4, "{fill:?}");
        assert!(plans.iter().all(|plan| !plan.overflow && plan.height <= 100.0), "{fill:?}");
        // (the three boxes in front of the break, and the one behind it)
        let text: Vec<_> = plans.iter().flat_map(|plan| &plan.columns).filter(|(start, end)| start != end).collect();
        assert_eq!((text[0].0, text.last().unwrap().1), (START, Position::Item(11)), "{fill:?}");
    }
}

/// Floats at the end of the content go on in as many fragments as they need.
#[test]
fn floats_that_wait_at_the_end_of_a_container_go_on_in_the_next_fragment() {
    for fill in [ColumnFill::BalanceAll, ColumnFill::Balance, ColumnFill::Auto] {
        for boxes in [1, 3, 12] {
            let mut inner = items(boxes);
            for _ in 0..9 {
                inner.float(40.0, FloatSide::Top);
            }
            let plans = fragments_of(inner, 2, fill, 100.0, 0.0);
            assert_eq!(plans.iter().map(floats_in).sum::<usize>(), 9, "{fill:?}, {boxes} boxes");
            assert!(plans.iter().all(|plan| !plan.overflow && plan.height <= 100.0), "{fill:?}, {boxes} boxes: {plans:?}");
        }
    }
}

/// Floats that take more than 0.7 of a column with text wait for the next one, except in the last column
/// of balanced columns, which has the rest of the content: if there is room for them in it, the container
/// ends.
#[test]
fn balanced_columns_end_a_container_if_all_of_its_floats_fit() {
    for fill in [ColumnFill::BalanceAll, ColumnFill::Balance, ColumnFill::Auto] {
        let mut inner = GalleyFlow::new();
        inner.content(20.0).float(40.0, FloatSide::Top).float(40.0, FloatSide::Top);
        let plans = fragments_of(inner, 1, fill, 100.0, 0.0);
        let ends: Vec<_> = plans.iter().map(|plan| (floats_in(plan), plan.floats_left)).collect();
        let expected = if fill == ColumnFill::Auto { vec![(1, true), (1, false)] } else { vec![(2, false)] };
        assert_eq!(ends, expected, "{fill:?}: {plans:?}");
    }
}

/// A float goes to the column that it is called for in if it has room there. In lower columns it waits for the next one,
/// which is found, too: one float is in each column.
#[test]
fn columns_with_floats_are_balanced_for_lower_heights_too() {
    let mut inner = GalleyFlow::new();
    inner.float(48.0, FloatSide::Top).float(48.0, FloatSide::Top).content(16.0);
    for _ in 0..3 {
        inner.break_at(BreakKind::Allowed, BreakLevel::Column).content(16.0);
    }
    let plans = fragments_of(inner, 2, ColumnFill::Balance, 200.0, 0.0);
    assert_eq!(plans.iter().map(|plan| (plan.height, plan.used.clone())).collect::<Vec<_>>(), [(80.0, vec![80.0, 80.0])]);
}

/// The boxes fit on the page without the edge at the end of the container, but not the float behind them.
/// The fragment leaves a box for the next one, which ends the container, instead of the float alone, even
/// if a break should be avoided there.
#[test]
fn a_fragment_without_room_for_the_edge_at_the_end_does_not_leave_only_floats() {
    for fill in [ColumnFill::BalanceAll, ColumnFill::Balance, ColumnFill::Auto] {
        let mut inner = GalleyFlow::new();
        inner.content(50.0).break_at(BreakKind::Avoid, BreakLevel::Column).content(40.0).float(40.0, FloatSide::Top);
        let plans = fragments_of(inner, 1, fill, 100.0, 20.0);
        let heights: Vec<_> = plans.iter().map(|plan| (plan.height, floats_in(plan), plan.floats_left)).collect();
        assert_eq!(heights, [(50.0, 0, false), (80.0, 1, false)], "{fill:?}: {plans:?}");
    }
}

/// The fragments of a container have its content in order, and every float once.
#[test]
fn the_fragments_of_a_container_have_all_of_its_content_once() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut waits = 0;
    for number in 0..1000 {
        let (mut inner, mut floats) = (GalleyFlow::new(), 0);
        for _ in 0..3 + rng.next(12) {
            for _ in 0..rng.next(5).saturating_sub(2) {
                inner.float(10.0 + 10.0 * rng.next(9) as f64, if rng.next(3) == 0 { FloatSide::Bottom } else { FloatSide::Top });
                floats += 1;
            }
            match rng.next(3) {
                0 => inner.content(10.0 * (1 + rng.next(6)) as f64),
                _ => inner.paragraph(&vec![10.0; 1 + rng.next(8) as usize], 2, 2, false),
            };
            match rng.next(4) {
                0 => inner.break_at(BreakKind::Forced, BreakLevel::Page),
                1 => inner.break_at(BreakKind::Forced, BreakLevel::Column),
                _ => inner.break_at(ALLOWED, BreakLevel::Column),
            };
        }
        inner.content(10.0);
        for _ in 0..rng.next(12).saturating_sub(5) {
            inner.float(10.0 + 10.0 * rng.next(9) as f64, if rng.next(3) == 0 { FloatSide::Bottom } else { FloatSide::Top });
            floats += 1;
        }
        let fill = [ColumnFill::BalanceAll, ColumnFill::Balance, ColumnFill::Auto][rng.next(3) as usize];
        let columns = 1 + rng.next(4) as usize;
        let content = inner.clone().finish(page(100.0)).0.items;
        let bottom = 10.0 * rng.next(2) as f32;
        let (length, context) = (content.len(), format!("{number}: {columns} columns, {fill:?}, {bottom} at the end, {content:?}"));
        let plans = fragments_of(inner, columns, fill, 100.0, bottom);
        let mut at = START;
        for plan in &plans {
            assert!((1..=columns).contains(&plan.columns.len()), "{context}\n{plan:?}");
            for &(start, end) in &plan.columns {
                assert_eq!(start, at, "{context}");
                at = end;
            }
        }
        assert_eq!(at, Position::Item(length), "{context}");
        assert_eq!(plans.iter().map(floats_in).sum::<usize>(), floats, "{context}");
        waits += u32::from(plans.iter().any(|plan| plan.end.is_some_and(|end| end.waiting.is_some())));
    }
    assert!(waits > 200, "{waits}");
}

/// Floats that are left over at the end of a container are like content that does not fit: the container
/// moves to a page that has room for all of them, if there is one.
#[test]
fn a_container_is_on_a_page_that_has_room_for_its_floats() {
    for fill in [ColumnFill::Balance, ColumnFill::BalanceAll, ColumnFill::Auto] {
        for (floats, expected) in [(2, 1), (5, 2), (6, 2), (9, 3)] {
            let mut flow = GalleyFlow::new();
            flow.content(50.0).break_(ALLOWED);
            let mut inner = GalleyFlow::new();
            inner.content(20.0);
            for _ in 0..floats {
                inner.float(30.0, FloatSide::Top);
            }
            flow.container(inner, 2, fill, (0.0, 0.0));
            let (pages, fills) = container_pages(flow, 100.0);
            assert_eq!(pages.len(), expected, "{fill:?}, {floats} floats: {pages:?}");
            assert!(fills.iter().all(|fill| !fill.overflow), "{fill:?}, {floats} floats");
            // (with the text, two floats fit on the first page and five on a page of their own. Six are on
            // two pages at least, and need no third one)
            assert_eq!(pages.get(1) == Some(&Position::Item(2)), [5, 9].contains(&floats), "{fill:?}, {floats} floats: {pages:?}");
            assert_eq!(fills.iter().any(|fill| fill.floats_left), floats > 5, "{fill:?}, {floats} floats");
        }
    }
}

#[test]
fn a_forced_page_break_in_a_container_continues_it_on_the_next_page() {
    // three boxes, a break, three boxes
    let mut inner = items(3);
    inner.break_at(BreakKind::Forced, BreakLevel::Page);
    inner.content(20.0).break_at(ALLOWED, BreakLevel::Column).content(20.0);
    inner.break_at(ALLOWED, BreakLevel::Column).content(20.0);
    let mut flow = GalleyFlow::new();
    flow.container(inner, 2, ColumnFill::Auto, (0.0, 0.0));
    let (pages, fills) = container_pages(flow, 100.0);
    // (items: box, break, box, break, box, forced break, box, ...)
    assert_eq!(pages, [START, in_container(0, 6)]);
    assert_eq!(used(&fills), [60.0, 60.0]);
}

#[test]
fn a_container_in_the_middle_of_a_page_has_what_is_left_of_it() {
    // 40 of content in front of the container leave 60: three boxes per column
    let mut flow = GalleyFlow::new();
    flow.content(40.0).break_(ALLOWED);
    let mut inner = items(8);
    inner.break_at(ALLOWED, BreakLevel::Column);
    flow.container(inner, 2, ColumnFill::Auto, (0.0, 0.0));
    let (pages, fills) = container_pages(flow, 100.0);
    // the first page has the 40 and a full fragment of six boxes, the second the other three
    assert_eq!(used(&fills), [100.0, 40.0]);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1], in_container(2, 12));
}

#[test]
fn the_content_after_a_container_starts_where_its_last_fragment_ends() {
    let mut flow = GalleyFlow::new();
    flow.container(items(12), 2, ColumnFill::Balance, (0.0, 0.0));
    flow.break_(ALLOWED).content(30.0);
    let (pages, fills) = container_pages(flow, 100.0);
    // two columns of five and a fragment of two boxes, balanced (one and one), and the
    // box after it
    assert_eq!(used(&fills), [100.0, 20.0 + 30.0]);
    assert_eq!(pages.len(), 2);
}

#[test]
fn a_container_that_cannot_hold_a_box_gets_a_page_of_its_own_for_it() {
    // a box of 150 in a container on a page of 100
    let mut inner = GalleyFlow::new();
    inner.content(150.0);
    let mut flow = GalleyFlow::new();
    flow.content(10.0).break_(ALLOWED);
    flow.container(inner, 2, ColumnFill::Balance, (0.0, 0.0));
    let (pages, fills) = container_pages(flow, 100.0);
    // the container does not start on the first page: nothing of it fits
    assert_eq!(pages.len(), 2);
    assert_eq!(used(&fills), [10.0, 150.0]);
    assert!(fills[1].overflow);
}

#[test]
fn the_padding_of_a_container_is_part_of_its_first_and_last_fragment() {
    // an edge of 10 on top and 5 at the bottom
    let mut flow = GalleyFlow::new();
    flow.container(items(15), 2, ColumnFill::Balance, (10.0, 5.0));
    let (_, fills) = container_pages(flow, 100.0);
    // 15 boxes: the first fragment has 90 for its columns (the edge is on top): four boxes in
    // each, 80 and 10 for the edge. The seven boxes that are left are balanced as four and three,
    // 80 and the edge at the bottom: 85.
    assert_eq!(used(&fills), [90.0, 85.0]);
}

#[test]
fn the_fragments_that_a_page_has_are_listed_for_its_layout() {
    let mut flow = GalleyFlow::new();
    flow.content(40.0).break_(ALLOWED);
    flow.container(items(8), 2, ColumnFill::Auto, (0.0, 0.0));
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let pages = kernel.realize(&solution).unwrap();
    let first = kernel.fragments(&solution.pages[0], pages[0].end);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].from, None);
    assert_eq!(first[0].room.available, 60.0);
    assert_eq!(first[0].end, Some(ContainerCut::at_item(12)));
    let second = kernel.fragments(&solution.pages[1], pages[1].end);
    assert_eq!(second[0].from, Some(ContainerCut::at_item(12)));
    assert_eq!(second[0].room.available, 100.0);
    assert_eq!(second[0].end, None);
}

#[test]
fn a_fragment_that_breaks_a_rule_inside_makes_the_container_start_on_the_next_page() {
    // A paragraph of three lines of 10 in two columns has room for two lines on the first page: it
    // would be an orphan in one column and a widow in the other. The container starts on the next
    // page, where the three lines are in one column.
    let mut flow = GalleyFlow::new();
    flow.content(80.0).break_(ALLOWED);
    let mut inner = GalleyFlow::new();
    inner.paragraph(&[10.0; 3], 2, 2, false);
    flow.container(inner, 2, ColumnFill::Balance, (0.0, 0.0));
    let (pages, fills) = container_pages(flow, 100.0);
    assert_eq!(pages, [START, Position::Item(2)]);
    assert_eq!(used(&fills), [80.0, 30.0]);
    assert!(fills.iter().all(|fill| !fill.orphan_violation && !fill.widow_violation));
}

#[test]
fn the_lines_that_the_next_fragment_starts_with_are_counted_against_the_widows() {
    // 61 lines of 10 in two columns of 300: the lines of a page are 30 and 29, so that the next
    // fragment has two lines and not one
    let mut inner = GalleyFlow::new();
    inner.paragraph(&[10.0; 61], 2, 2, false);
    let mut flow = GalleyFlow::new();
    flow.container(inner, 2, ColumnFill::Balance, (0.0, 0.0));
    let (problem, mut service) = flow.finish(page(300.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let fills = kernel.realize(&solution).unwrap();
    assert_eq!(used(&fills), [300.0, 20.0]);
    assert!(fills.iter().all(|fill| !fill.widow_violation && !fill.orphan_violation));
    // the second fragment starts 59 lines into the paragraph
    let second = kernel.position(solution.pages[1].at);
    assert_eq!(second, Position::InContainer { item: 0, cut: ContainerCut { cut: Some(Cut(59)), ..ContainerCut::at_item(0) } });
}

// Containers in containers.

/// The boxes and the lines that the pages of a flow have in their order, through all the containers
/// that are split, as the numbers of the columns that they are in: the page, then the column of the
/// container on it, and so on.
struct Placed {
    /// By box: where it is.
    boxes: Vec<(NodeRef, Vec<usize>)>,
    /// By line: the paragraph, the number of the line, and where it is.
    lines: Vec<(ParId, u32, Vec<usize>)>,
    /// The columns of every fragment: how high they are, and the room that the fragment has.
    columns: Vec<(f32, f32)>,
    /// The floats of the columns.
    floats: Vec<BoxRef>,
}

impl Placed {
    fn new() -> Self {
        Placed { boxes: vec![], lines: vec![], columns: vec![], floats: vec![] }
    }

    /// Adds what a page or a column has from `start` to `end`, and with the fragments that it has of the
    /// containers. The columns of a fragment are the ones that are chosen for the room that it was
    /// chosen for.
    fn add(&mut self, service: &mut GalleyService, items: &[Item], (start, end): (Position, Position), fragments: &[PageFragment], at: &[usize]) {
        let mut fragments = fragments.iter();
        let last = end.item() + usize::from(!matches!(end, Position::Item(_)));
        for item in start.item()..last {
            match items[item] {
                Item::Box { node } => self.boxes.push((node, at.to_vec())),
                Item::Paragraph { id, .. } => {
                    let line = |position: Position| match position {
                        Position::InParagraph { item: cut_in, cut } if cut_in == item => Some(cut.0),
                        _ => None,
                    };
                    let count = service.lines(id, None, 300.0, &[]).len() as u32;
                    let lines = line(start).unwrap_or(0)..line(end).unwrap_or(count);
                    self.lines.extend(lines.map(|line| (id, line, at.to_vec())));
                }
                Item::Container { node, .. } => {
                    let fragment = fragments.next().expect("a fragment of the container is on the page");
                    assert_eq!(fragment.container, node);
                    if service.lanes(node).is_some() {
                        self.add_row(service, fragment, at);
                        continue;
                    }
                    let (container, plan) = service.plan_of(node, fragment.from, fragment.scope, fragment.room);
                    assert_eq!(plan.end, fragment.end);
                    for (column, &range) in plan.columns.iter().enumerate() {
                        let at: Vec<usize> = at.iter().copied().chain([column]).collect();
                        self.columns.push((plan.used[column], fragment.room.available as f32));
                        self.floats.extend(plan.floats.get(column).iter().map(|&(float, _)| float));
                        self.add(service, &container, range, plan.fragments.get(column), &at);
                    }
                }
                _ => {}
            }
        }
        assert!(fragments.next().is_none(), "every fragment is of a container on the page");
    }

    /// Adds what a page has of a row: every lane from where it was cut to where it is.
    fn add_row(&mut self, service: &mut GalleyService, fragment: &PageFragment, at: &[usize]) {
        let lanes = service.lanes(fragment.container).unwrap().to_vec();
        let from = service.lane_cuts(fragment.container, fragment.from);
        let ends = match fragment.end {
            Some(end) => service.lane_cuts(fragment.container, Some(end)),
            None => vec![LaneCut::End; lanes.len()],
        };
        for (number, (&lane, (&from, &end))) in lanes.iter().zip(from.iter().zip(&ends)).enumerate() {
            // (a lane that has ended, or waits for the next page)
            if from == end {
                continue;
            }
            // the room that it was filled for is the one of the page, or one of the lower ones
            let after = |plan: &FragmentPlan| plan.end.map_or(LaneCut::End, LaneCut::At);
            let less: Vec<f64> = [0.0].into_iter().chain(service.earlier.clone()).collect();
            let (content, plan) = less
                .into_iter()
                .map(|less| service.plan_of(lane, from.goes_on_at(), fragment.scope, fragment.room.with_available(fragment.room.available - less)))
                .find(|(_, plan)| after(plan) == end)
                .expect("the lane has a fragment that ends there");
            let at: Vec<usize> = at.iter().copied().chain([number]).collect();
            self.columns.push((plan.used[0], fragment.room.available as f32));
            self.floats.extend(plan.floats.get(0).iter().map(|&(float, _)| float));
            self.add(service, &content, plan.columns[0], plan.fragments.get(0), &at);
        }
    }
}

/// The pages of the flow that the exact solver chooses.
fn placed(flow: GalleyFlow, block_size: f32, in_turn: bool) -> (Vec<PageFill>, Placed) {
    let (problem, mut service) = flow.finish(page(block_size));
    service.in_turn = in_turn;
    let (pages, fills) = {
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        let fills = kernel.realize(&solution).unwrap();
        let pages: Vec<_> = solution
            .pages
            .iter()
            .zip(&fills)
            .map(|(start, fill)| {
                let range = (kernel.position(start.at), kernel.position(fill.end));
                (range, kernel.fragments(start, fill.end).to_vec())
            })
            .collect();
        (pages, fills)
    };
    let mut placed = Placed::new();
    for (number, (range, fragments)) in pages.iter().enumerate() {
        placed.add(&mut service, &problem.items, *range, fragments, &[number]);
    }
    (fills, placed)
}

/// Two columns in the first of two columns: the cuts are numbered through.
#[test]
fn the_numbers_of_the_items_in_a_cut_go_through_the_containers() {
    let mut flow = GalleyFlow::new();
    let mut middle = GalleyFlow::new();
    middle.content(20.0).break_at(ALLOWED, BreakLevel::Column).container(items(3), 2, ColumnFill::Auto, (0.0, 0.0));
    middle.break_at(ALLOWED, BreakLevel::Column).paragraph(&[10.0; 4], 1, 1, false);
    flow.container(middle, 2, ColumnFill::Auto, (0.0, 0.0));
    let (problem, service) = flow.finish(page(100.0));
    let [Item::Container { node, .. }] = problem.items[..] else { panic!("one container") };
    let numbering = service.numbering(node);
    // (a box, a break and the container, the three boxes and the breaks between them and their end, a break and the paragraph)
    assert_eq!(numbering.len(), 3 + 6 + 2);
    let inner = Numbering::new(&items(3).finish(page(100.0)).0.items, |_| 0);
    let positions = (0..=2).map(Position::Item)
        .chain((1..=5).map(|item| Position::InContainer { item: 2, cut: inner.cut(Position::Item(item)) }))
        .chain([Position::Item(3), Position::Item(4), cut(4, 2), Position::Item(5)]);
    let mut last = None;
    for position in positions {
        let cut = numbering.cut(position);
        assert_eq!(numbering.position(cut), position);
        assert!(last < Some(cut), "{last:?} {cut:?}");
        last = Some(cut);
    }
    // floats of the container in it that wait, also behind the last of its items
    for item in 3..=5 {
        let cut = inner.cut(Position::Item(item)).with_waiting(Some(2));
        let position = Position::InContainer { item: 2, cut };
        assert_eq!(numbering.cut(position).waiting, Some(3 + 2));
        assert_eq!(numbering.position(numbering.cut(position)), position);
    }
}

/// A container in a container is split as the outer one is: into its columns, and with it over pages.
#[test]
fn a_container_in_a_container_is_split_over_columns_and_pages() {
    // 26 boxes of 20 on pages of 100: 5 in a column, 10 in the two columns in a column, and 20 on a page
    let mut middle = GalleyFlow::new();
    middle.container(items(26), 2, ColumnFill::Auto, (0.0, 0.0));
    let mut flow = GalleyFlow::new();
    flow.container(middle, 2, ColumnFill::Auto, (0.0, 0.0));
    let (fills, placed) = placed(flow, 100.0, false);
    assert_eq!(used(&fills), [100.0, 100.0]);
    let expected: Vec<_> = (0..26).map(|number| vec![number / 20, number / 10 % 2, number / 5 % 2]).collect();
    assert_eq!(placed.boxes.into_iter().map(|(_, at)| at).collect::<Vec<_>>(), expected);
}

/// The columns around a container are balanced with it in them, though each height gives it only one
/// place to end.
#[test]
fn columns_with_a_container_in_them_are_balanced() {
    let mut middle = GalleyFlow::new();
    middle.container(items(12), 1, ColumnFill::Auto, (0.0, 0.0));
    let mut flow = GalleyFlow::new();
    flow.container(middle, 3, ColumnFill::Balance, (0.0, 0.0));
    let (fills, placed) = placed(flow, 200.0, false);
    // (four boxes in each, as if they were in the columns themselves)
    assert_eq!(used(&fills), [80.0]);
    let expected: Vec<_> = (0..12).map(|number| vec![0, number / 4, 0]).collect();
    assert_eq!(placed.boxes.into_iter().map(|(_, at)| at).collect::<Vec<_>>(), expected);
}

/// A forced page break ends the columns that it is in and all the ones around them, and a column break
/// only the innermost column.
#[test]
fn a_forced_page_break_in_a_container_in_a_container_ends_both() {
    for (level, expected) in [
        (BreakLevel::Page, [vec![0, 0, 0], vec![1, 0, 0]]),
        (BreakLevel::Column, [vec![0, 0, 0], vec![0, 0, 1]]),
    ] {
        for fill in [ColumnFill::Auto, ColumnFill::Balance, ColumnFill::BalanceAll] {
            let mut inner = GalleyFlow::new();
            inner.content(20.0).break_at(BreakKind::Forced, level).content(20.0);
            let mut middle = GalleyFlow::new();
            middle.container(inner, 2, fill, (0.0, 0.0));
            let mut flow = GalleyFlow::new();
            flow.container(middle, 2, fill, (0.0, 0.0));
            let (_, placed) = placed(flow, 100.0, false);
            assert_eq!(placed.boxes.into_iter().map(|(_, at)| at).collect::<Vec<_>>(), expected, "{level:?} {fill:?}");
        }
    }
}

/// The last column there can be has all that is left of a container in it.
#[test]
fn the_last_column_has_the_rest_of_a_container() {
    for fill in [ColumnFill::Auto, ColumnFill::Balance] {
        let mut flow = GalleyFlow::new();
        flow.container(items(10), 1, ColumnFill::Auto, (0.0, 5.0));
        let (problem, mut service) = flow.finish(page(100.0));
        let numbering = Numbering::new(&problem.items, |container| service.numbering(container).len());
        let content = Content { items: &problem.items, repeats: &[], numbering: &numbering };
        let columns = Columns { count: 2, inline: 300.0, fill, in_turn: false, footnote_area: None };
        let mut plan = FragmentPlan::default();
        // the columns are too low for the boxes, and there are no more than two
        plan_columns(&mut service, content, columns, None, ColumnRoom::Fixed(60.0), Variants::default(), &mut plan);
        assert_eq!((plan.used.clone(), plan.overflow, plan.end), (vec![60.0, 145.0], true, None), "{fill:?}");
        // columns that are as high as they have to be: the edge is in the second one
        plan_columns(&mut service, content, columns, None, ColumnRoom::Content { content: 205.0 }, Variants::default(), &mut plan);
        assert_eq!((plan.used.clone(), plan.overflow, plan.end), (vec![100.0, 105.0], false, None), "{fill:?}");
    }
}

/// The header and the footer of a table are repeated in the columns that go on inside of it.
#[test]
fn the_columns_of_a_container_repeat_the_header_and_the_footer_of_a_table() {
    let mut flow = GalleyFlow::new();
    // a header of 20, nine rows of 20 and a footer of 10, which has a row in front of it
    flow.content(20.0);
    for _ in 0..9 {
        flow.break_at(ALLOWED, BreakLevel::Column).content(20.0);
    }
    flow.break_at(BreakKind::Avoid, BreakLevel::Column).content(10.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let node = |item: usize| match problem.items[item] {
        Item::Box { node } => node,
        _ => panic!("a box"),
    };
    let last = problem.items.len() - 1;
    let repeats = [
        Repeat { from: 1, to: last + 1, node: node(0), footer: false },
        Repeat { from: 0, to: last, node: node(last), footer: true },
    ];
    let numbering = Numbering::new(&problem.items, |_| 0);
    let columns = Columns { count: 3, inline: 300.0, fill: ColumnFill::Auto, in_turn: false, footnote_area: None };
    for (repeats, used) in [(&[][..], vec![80.0, 100.0, 30.0]), (&repeats[..], vec![90.0, 90.0, 90.0])] {
        let content = Content { items: &problem.items, repeats, numbering: &numbering };
        let room = ColumnRoom::Fragment { available: 100.0, fresh: 100.0, bottom: 0.0, page_breaks: true };
        let mut plan = FragmentPlan::default();
        plan_columns(&mut service, content, columns, None, room, Variants::default(), &mut plan);
        assert_eq!((plan.used.clone(), plan.end), (used, None));
    }
}

/// A random flow with containers in it, `depth` deep, and the number of boxes and of lines in it. The flows
/// that have as many containers in them as `floats` have floats.
fn random_nested(rng: &mut Rng, depth: usize, floats: Option<usize>, counts: &mut (usize, usize)) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    let level = if rng.next(2) == 0 { BreakLevel::Column } else { BreakLevel::Page };
    for _ in 0..2 + rng.next(5) {
        match rng.next(if depth > 0 { 5 } else { 3 }) {
            0 | 1 => {
                flow.content(10.0 * (1 + rng.next(5)) as f64);
                counts.0 += 1;
            }
            2 => {
                let lines = 1 + rng.next(9) as usize;
                flow.paragraph(&vec![10.0; lines], 1 + rng.next(2) as u32, 1 + rng.next(2) as u32, false);
                counts.1 += lines;
            }
            _ => {
                let inner = random_nested(rng, depth - 1, floats, counts);
                let fill = [ColumnFill::Auto, ColumnFill::Balance, ColumnFill::BalanceAll][rng.next(3) as usize];
                let edges = (5.0 * rng.next(2) as f64, 5.0 * rng.next(2) as f64);
                flow.container(inner, 1 + rng.next(3) as usize, fill, edges);
            }
        }
        if floats == Some(depth) && rng.next(2) == 0 {
            flow.float(10.0 * (1 + rng.next(5)) as f64, [FloatSide::Top, FloatSide::Bottom][rng.next(2) as usize]);
        }
        match rng.next(9) {
            0 => flow.break_at(BreakKind::Forced, level),
            1 => flow.break_at(BreakKind::Avoid, level),
            _ => flow.break_at(ALLOWED, level),
        };
    }
    flow.content(10.0);
    counts.0 += 1;
    flow
}

/// A flow of boxes with containers of one column in it, `depth` deep. `plain` gets the same boxes without
/// the containers.
fn in_one_column(rng: &mut Rng, depth: usize, plain: &mut GalleyFlow) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    let count = 1 + rng.next(8);
    for number in 0..count {
        if depth > 0 && rng.next(2) == 0 {
            flow.container(in_one_column(rng, depth - 1, plain), 1, ColumnFill::Auto, (0.0, 0.0));
        } else {
            let extent = 10.0 * (1 + rng.next(6)) as f64;
            flow.content(extent);
            plain.content(extent);
        }
        if number + 1 < count {
            let kind = if rng.next(12) == 0 { BreakKind::Forced } else { ALLOWED };
            flow.break_(kind);
            plain.break_(kind);
        }
    }
    flow
}

/// A container with one column that is filled takes as many pages as its content does without it, however
/// deep it is. (Which of the pages have some room left can differ: the galley has only the fullest column
/// for a page, and the pages of the content can end anywhere.)
#[test]
fn a_container_with_one_column_is_split_as_its_content() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    let mut split = 0;
    for number in 0..150 {
        let mut plain = GalleyFlow::new();
        let nested = in_one_column(&mut rng, 3, &mut plain);
        let (_, fills) = solve(nested, 100.0);
        let (_, expected) = solve(plain, 100.0);
        assert_eq!(fills.len(), expected.len(), "{number}: {:?} {:?}", used(&fills), used(&expected));
        assert_eq!(used(&fills).iter().sum::<f32>(), used(&expected).iter().sum::<f32>(), "{number}");
        split += u32::from(fills.len() > 3);
    }
    assert!(split > 50, "{split}");
}

/// Whatever is in whatever: all the content is there once, in its order, and the columns are not higher
/// than what they are in, if a box is not.
#[test]
fn containers_in_containers_have_all_of_their_content_once() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut deep, mut split) = (0, 0);
    for number in 0..120 {
        let mut counts = (0, 0);
        let flow = random_nested(&mut rng, 3, None, &mut counts);
        let (fills, placed) = placed(flow, 100.0, number % 2 == 1);
        assert_eq!((placed.boxes.len(), placed.lines.len()), counts, "{number}");
        // (no page is higher than it can be: the boxes are at most 50 high, and the edges around them 30)
        assert!(fills.iter().all(|fill| !fill.overflow && fill.used <= 100.0), "{number}: {:?}", used(&fills));
        assert!(placed.columns.iter().all(|&(used, room)| used <= room + 0.01), "{number}: {:?}", placed.columns);
        let mut seen = std::collections::HashSet::new();
        assert!(placed.boxes.iter().all(|&(node, _)| seen.insert(node.0)), "{number}");
        let mut seen = std::collections::HashSet::new();
        assert!(placed.lines.iter().all(|&(par, line, _)| seen.insert((par.0, line))), "{number}");
        // the lines of a paragraph are in order, and so are the columns that they are in
        for pair in placed.lines.windows(2) {
            assert!(pair[0].0 != pair[1].0 || (pair[0].1 + 1 == pair[1].1 && pair[0].2 <= pair[1].2), "{number}");
        }
        deep += u32::from(placed.boxes.iter().any(|(_, at)| at.len() == 4));
        split += u32::from(fills.len() > 1);
    }
    assert!(deep > 30 && split > 60, "{deep} {split}");
}

/// The floats of a container in a container that wait for a column are in the next fragment of it.
#[test]
fn random_containers_in_containers_place_all_of_their_floats() {
    let mut rng = Rng(0x0fed_cba9_8765_4321);
    let (mut floats, mut split) = (0, 0);
    for number in 0..120 {
        let mut counts = (0, 0);
        let flow = random_nested(&mut rng, 3, Some(number % 3), &mut counts);
        let expected: usize = flow.floats();
        let (fills, placed) = placed(flow, 100.0, number % 2 == 1);
        assert_eq!((placed.boxes.len(), placed.lines.len(), placed.floats.len()), (counts.0, counts.1, expected), "{number}");
        let seen: std::collections::HashSet<u32> = placed.floats.iter().map(|float| float.0).collect();
        assert_eq!(seen.len(), expected, "{number}");
        floats += expected;
        split += u32::from(fills.len() > 1);
    }
    assert!(floats > 300 && split > 60, "{floats} {split}");
}

/// Columns that are filled in turn break no rule, and are the same in every room between their height and the
/// one that they were made for: what the layout service relies on to ask less often.
#[test]
fn columns_that_are_filled_in_turn_are_the_same_in_all_rooms_that_they_fit_in() {
    let mut rng = Rng(0x1357_9bdf_0246_8ace);
    let (mut in_turn, mut ended, mut compared) = (0, 0, 0);
    for number in 0..300 {
        let (problem, mut service) = random_nested(&mut rng, 0, None, &mut (0, 0)).finish(page(100.0));
        let numbering = Numbering::new(&problem.items, |_| 0);
        let content = Content { items: &problem.items, repeats: &[], numbering: &numbering };
        let columns = Columns { count: 1 + number % 3, inline: 300.0, fill: ColumnFill::Auto, in_turn: true, footnote_area: None };
        let mut plan = |available: f32| {
            let mut plan = FragmentPlan::default();
            let room = ColumnRoom::Fragment { available, fresh: available, bottom: 0.0, page_breaks: true };
            plan_columns(&mut service, content, columns, None, room, Variants::default(), &mut plan);
            plan
        };
        for available in [30.0, 50.0, 85.0] {
            let highest = plan(available);
            if !highest.in_turn {
                continue;
            }
            assert!(!(highest.avoid_violation || highest.orphan_violation || highest.widow_violation || highest.overflow), "{number}");
            assert!(highest.height <= available, "{number}");
            in_turn += 1;
            ended += u32::from(highest.end.is_none());
            let mut lower = highest.height;
            while lower < available {
                let plan = plan(lower);
                assert_eq!((&plan.columns, plan.end, &plan.used), (&highest.columns, highest.end, &highest.used), "{number}: {lower} {available}");
                compared += 1;
                lower += 5.0;
            }
        }
    }
    assert!(in_turn > 400 && ended > 40 && compared > 300, "{in_turn} {ended} {compared}");
}

/// Balanced columns are higher than they could be if that is what it takes to end a column at a forced break.
#[test]
fn balanced_columns_end_at_the_forced_breaks() {
    let content = |boxes: &[usize]| {
        let mut flow = GalleyFlow::new();
        for (index, &count) in boxes.iter().enumerate() {
            if index > 0 {
                flow.break_at(BreakKind::Forced, BreakLevel::Column);
            }
            for number in 0..count {
                if number > 0 {
                    flow.break_at(ALLOWED, BreakLevel::Column);
                }
                flow.content(10.0);
            }
        }
        flow
    };
    let columns = |boxes: &[usize], count| fragments_of(content(boxes), count, ColumnFill::Balance, 100.0, 0.0);
    let used = |plans: Vec<FragmentPlan>| plans.into_iter().map(|plan| plan.used).collect::<Vec<_>>();
    // (six boxes of the first ten would make a lower container)
    assert_eq!(used(columns(&[10, 1], 2)), [vec![100.0, 10.0]]);
    assert_eq!(used(columns(&[1, 6], 2)), [vec![10.0, 60.0]]);
    // what is between two breaks is still balanced where there are columns for it
    assert_eq!(used(columns(&[8, 1], 3)), [vec![40.0, 40.0, 10.0]]);
    // with more breaks than columns, the container goes on in the next fragment
    assert_eq!(used(columns(&[6, 1, 1], 2)), [vec![60.0, 10.0], vec![10.0]]);
    // a container that is not split has the rest in its last column
    let (problem, mut service) = content(&[6, 1, 1]).finish(page(100.0));
    let numbering = Numbering::new(&problem.items, |_| 0);
    let content = Content { items: &problem.items, repeats: &[], numbering: &numbering };
    let of_columns = Columns { count: 2, inline: 300.0, fill: ColumnFill::Balance, in_turn: false, footnote_area: None };
    let mut plan = FragmentPlan::default();
    plan_columns(&mut service, content, of_columns, None, ColumnRoom::Content { content: 80.0 }, Variants::default(), &mut plan);
    assert_eq!(plan.used, [60.0, 20.0]);
}

#[test]
fn a_problem_can_start_in_the_middle_of_its_items() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0).break_(ALLOWED).content(20.0).break_(ALLOWED).content(30.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let problem = problem.starting_at(Position::Item(2));
    let mut kernel = Kernel::new(&problem, &mut service);
    let first = kernel.first_page();
    assert_eq!(kernel.position(first.at), Position::Item(2));
    assert_eq!(used(&kernel.candidates(&first).to_vec()), [20.0, 50.0]);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    assert_eq!(solution.pages, [first]);
    assert_eq!(used(&kernel.realize(&solution).unwrap()), [50.0]);
}

#[test]
fn the_pages_of_a_fragment_end_where_the_last_of_them_does() {
    // five boxes in two columns of 40: the fragment ends after the fourth box
    let mut inner = GalleyFlow::new();
    for index in 0..5 {
        if index > 0 {
            inner.break_at(ALLOWED, BreakLevel::Column);
        }
        inner.content(20.0);
    }
    let (problem, mut service) = inner.finish(page(40.0));
    let problem = problem.with_level(BreakLevel::Column).with_page_limit(2).as_fragment();
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    // two pages, and the place where the fragment ends
    let (pages, end) = solution.fragment_end().unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(kernel.position(end.at), Position::Item(8));
    assert_eq!(used(&kernel.realize(&solution).unwrap()), [40.0, 40.0]);
    assert!(!kernel.is_end(end.at));
    assert!(kernel.is_final(&end));
}

// The search in a graph, on graphs that are not the pages of a document.

/// A graph given by its edges: `(from, to, cost)`. The nodes are numbered in the order in which
/// they are taken, and the last one is the end.
struct Toy {
    edges: Vec<(usize, usize, u32)>,
    last: usize,
}

impl Graph for Toy {
    type Node = usize;
    type Edge = u32;
    type Key = usize;
    type Rank = usize;

    fn start(&mut self) -> usize {
        0
    }

    fn key(&mut self, node: &usize) -> usize {
        *node
    }

    fn rank(&mut self, key: usize) -> usize {
        key
    }

    fn is_end(&mut self, node: &usize) -> bool {
        *node == self.last
    }

    fn edges(&mut self, node: &usize, out: &mut Vec<(u32, usize)>) {
        out.extend(self.edges.iter().filter(|(from, ..)| from == node).map(|&(_, to, cost)| (cost, to)));
    }
}

fn toy_path(edges: &[(usize, usize, u32)], last: usize, sum: bool) -> Option<Vec<usize>> {
    let mut graph = Toy {
        edges: edges.to_vec(),
        last,
    };
    let path = shortest_path(
        &mut graph,
        0u32,
        &mut |edge: &u32| Some(*edge),
        &mut |so_far, edge, _| if sum { so_far + edge } else { (*so_far).max(*edge) },
    )?;
    let mut nodes = path.nodes;
    nodes.push(path.end);
    Some(nodes)
}

#[test]
fn the_search_finds_the_cheapest_path_of_any_graph() {
    // 0 -> 1 -> 3 costs 10 and 0 -> 2 -> 3 costs 9
    let edges = [(0, 1, 5), (1, 3, 5), (0, 2, 1), (2, 3, 8)];
    assert_eq!(toy_path(&edges, 3, true), Some(vec![0, 2, 3]));
    // the maximum of the costs of the edges is 5 and 8: the other path is the one
    assert_eq!(toy_path(&edges, 3, false), Some(vec![0, 1, 3]));
}

#[test]
fn of_paths_that_cost_the_same_the_one_that_goes_through_the_earlier_node_wins() {
    let edges = [(0, 2, 1), (0, 1, 1), (2, 3, 1), (1, 3, 1)];
    assert_eq!(toy_path(&edges, 3, true), Some(vec![0, 1, 3]));
}

#[test]
fn a_graph_without_a_way_to_its_end_has_no_path() {
    assert_eq!(toy_path(&[(0, 1, 1)], 2, true), None);
}

#[test]
fn an_edge_that_cannot_be_taken_is_left_out() {
    let mut graph = Toy {
        edges: vec![(0, 1, 1), (0, 2, 7), (1, 3, 1), (2, 3, 1)],
        last: 3,
    };
    // the cheap way is not allowed
    let path = shortest_path(
        &mut graph,
        0u32,
        &mut |edge: &u32| (*edge != 1).then_some(*edge),
        &mut |so_far, edge, _| so_far + edge,
    );
    assert!(path.is_none(), "every way to the end has an edge of cost 1: {path:?}");
}

// A page that ends at any cut of a paragraph, not only where a line of the paragraph ends.

/// A layout service with paragraphs that can be broken after any of their units, which are 10
/// high. It breaks a paragraph into lines of three units, and a part of it that ends at a cut
/// into lines of three units, too, and a shorter last line. A cut is the number of units in front
/// of it.
struct Units {
    units: Vec<u32>,
    note: Option<Cut>,
}

impl Units {
    fn chunk(from: u32, to: u32) -> Vec<ParLine> {
        let mut lines = vec![];
        let mut at = from;
        while at < to {
            let end = (at + 3).min(to);
            lines.push(ParLine {
                hyphen_limit: crate::HyphenLimit::None,
                demerits: 0.0,
                badness: 0.0,
                extent: 10.0 * f64::from(end - at),
                end: Cut(end),
            });
            at = end;
        }
        lines
    }
}

impl LayoutService for Units {
    fn extent(&mut self, _node: NodeRef, _page_inline: f32) -> f64 {
        unimplemented!("the flows of these tests have only paragraphs")
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, _page_inline: f32, _room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        Self::chunk(from.map_or(0, |cut| cut.0), self.units[par.0 as usize]).into()
    }

    fn lines_to(&mut self, par: ParId, from: Option<Cut>, to: Cut, _page_inline: f32, _room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        assert!(to.0 <= self.units[par.0 as usize]);
        Self::chunk(from.map_or(0, |cut| cut.0), to.0).into()
    }

    fn footnote_calls(&self, _: ParId, from: Option<Cut>, to: Option<Cut>) -> Vec<crate::FootnoteCall> {
        match self.note {
            Some(at) if from.is_none_or(|from| from.0 < at.0) && to.is_none_or(|to| at.0 <= to.0) => {
                vec![crate::FootnoteCall { note: BoxRef(0), policy: crate::FootnotePolicy::Auto }]
            }
            _ => vec![],
        }
    }

    fn float_extent(&mut self, _: BoxRef, _: f32) -> f64 {
        40.0
    }

    fn content_extent(&mut self, _root: BoxRef, _inline: f32) -> f64 {
        unimplemented!()
    }

    fn extent_in(&mut self, _root: BoxRef, _node: NodeRef, _inline: f32) -> f64 {
        unimplemented!()
    }

    fn lines_in(&mut self, _root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        self.lines(par, from, inline, room)
    }
}

/// A page of 100 and one paragraph.
fn one_paragraph(orphans: u32, widows: u32) -> Problem {
    Problem::new(
        page(100.0),
        vec![Item::Paragraph {
            id: ParId(0),
            orphans,
            widows,
            avoid_inside: false,
        }],
    )
}

fn end_cut(kernel: &Kernel<'_>, fill: &PageFill) -> Cut {
    match kernel.position(fill.end) {
        Position::InParagraph { cut, .. } => cut,
        other => panic!("the page ends in a paragraph, not at {other:?}"),
    }
}

#[test]
fn a_page_can_end_at_a_cut_that_no_line_of_the_paragraph_ends_at() {
    // ten units: the lines of the paragraph are 3, 3, 3 and 1 units, and end at 3, 6 and 9
    let problem = one_paragraph(1, 1);
    let mut service = Units { units: vec![10], note: None };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let ends: Vec<Cut> = kernel
        .candidates(&start)
        .to_vec()
        .iter()
        .filter(|fill| matches!(kernel.position(fill.end), Position::InParagraph { .. }))
        .map(|fill| end_cut(&kernel, fill))
        .collect();
    assert_eq!(ends, [Cut(3), Cut(6), Cut(9)]);
    // a page that ends after four units: two lines, of 3 and of 1 unit
    let fill = kernel.fill_at(&start, 0, Cut(4)).expect("a page can end after four units");
    assert_eq!(end_cut(&kernel, &fill), Cut(4));
    assert_eq!(fill.used, 40.0);
    assert!(!fill.orphan_violation && !fill.widow_violation && !fill.overflow);
    // the next page continues there: lines of three units from the fourth on
    let next = kernel.next_page(&start, &fill).expect("the paragraph goes on");
    let rest = kernel.candidates(&next).to_vec();
    assert_eq!(rest.last().map(|fill| (fill.used, kernel.is_end(fill.end))), Some((60.0, true)));
    // a solution with such a page is valid
    let pages = kernel
        .realize(&Solution::new(vec![start, next]))
        .expect("a page can end at any cut");
    assert_eq!(pages.iter().map(|fill| fill.used).collect::<Vec<_>>(), [40.0, 60.0]);
}

#[test]
fn an_explicit_cut_keeps_the_footnote_with_the_text_that_calls_it() {
    let problem = one_paragraph(1, 1);
    let mut service = Units { units: vec![10], note: Some(Cut(5)) };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let before = kernel.fill_at(&start, 0, Cut(4)).unwrap();
    assert_eq!(before.used, 40.0);
    assert!(kernel.float_boxes(before.placed).is_empty());

    let through = kernel.fill_at(&start, 0, Cut(5)).unwrap();
    assert_eq!(through.used, 90.0);
    assert_eq!(kernel.float_boxes(through.placed), [(BoxRef(0), FloatSide::Footnote)]);

    let next = kernel.next_page(&start, &through).unwrap();
    let pages = kernel.realize(&Solution::new(vec![start, next])).unwrap();
    assert_eq!(pages[0].placed, through.placed);
    assert!(kernel.float_boxes(pages[1].placed).is_empty());
}

#[test]
fn the_lines_of_a_page_that_ends_at_any_cut_count_for_orphans_and_widows() {
    // two lines are on the page that ends after four units, and one line of the paragraph is
    // left for the page after it
    let problem = one_paragraph(3, 1);
    let mut service = Units { units: vec![10], note: None };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let fill = kernel.fill_at(&start, 0, Cut(4)).unwrap();
    assert!(fill.orphan_violation, "two lines are fewer than the three that orphans asks for");
    // the page after the cut has the lines of units 4 to 10, which are two lines: widows of three
    // are broken there
    let next = kernel.next_page(&start, &fill).unwrap();
    let rest = kernel.candidates(&next).to_vec();
    assert!(rest.iter().all(|fill| !fill.widow_violation || kernel.is_end(fill.end)));
    let problem = one_paragraph(1, 3);
    let mut service = Units { units: vec![10], note: None };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let fill = kernel.fill_at(&start, 0, Cut(4)).unwrap();
    let next = kernel.next_page(&start, &fill).unwrap();
    let last = kernel.candidates(&next).to_vec().pop().unwrap();
    assert!(last.widow_violation, "two lines are left for the page after the cut: fewer than 3");
}

#[test]
fn a_page_that_cannot_end_in_a_paragraph_is_not_listed() {
    let problem = Problem::new(
        page(100.0),
        vec![
            Item::Gap { node: NodeRef(0) },
            Item::Paragraph { id: ParId(0), orphans: 1, widows: 1, avoid_inside: false },
        ],
    );
    let mut service = Units { units: vec![10], note: None };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    // item 0 is not a paragraph, and there is no item 5
    assert!(kernel.fill_at(&start, 0, Cut(4)).is_none());
    assert!(kernel.fill_at(&start, 5, Cut(4)).is_none());
}

#[test]
fn a_service_that_does_not_count_demerits_has_one_way_to_break_a_paragraph() {
    let mut service = Units { units: vec![10], note: None };
    for extra in [0, 1, 3] {
        let variants = service.variants(ParId(0), None, 300.0, &[], extra);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0], service.lines(ParId(0), None, 300.0, &[]));
    }
    // (and it has no demerits to count)
    assert!(service.lines(ParId(0), None, 300.0, &[]).iter().all(|line| line.demerits == 0.0));
}

// Pages that choose among the ways to break a paragraph.

/// A layout service with paragraphs of `units` units that has a few ways to break each of them,
/// into lines of 20: lines of three units (the first way), of four (a line fewer, looser), of two
/// (a line more, which is too bad for a tolerance of 200). A cut is the number of units in front of
/// it.
struct Ways {
    units: Vec<u32>,
}

impl Ways {
    /// The lines of `per_line` units from `from` to `to`, whose demerits and badness are given.
    fn breaking(from: u32, to: u32, per_line: u32, demerits: f64, badness: f64) -> Vec<ParLine> {
        let mut lines = vec![];
        let mut at = from;
        while at < to {
            let end = (at + per_line).min(to);
            lines.push(ParLine {
                hyphen_limit: crate::HyphenLimit::None,
                extent: 20.0,
                end: Cut(end),
                demerits,
                badness,
            });
            at = end;
        }
        lines
    }
}

impl LayoutService for Ways {
    fn extent(&mut self, _node: NodeRef, _page_inline: f32) -> f64 {
        unimplemented!()
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, _page_inline: f32, _room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        Self::breaking(from.map_or(0, |cut| cut.0), self.units[par.0 as usize], 3, 100.0, 0.0).into()
    }

    fn variants(
        &mut self,
        par: ParId,
        from: Option<Cut>,
        _page_inline: f32,
        _room: &[crate::PlacedFloat],
        extra: u32,
    ) -> Vec<std::rc::Rc<[ParLine]>> {
        let (from, total) = (from.map_or(0, |cut| cut.0), self.units[par.0 as usize]);
        let mut ways = vec![Self::breaking(from, total, 3, 100.0, 0.0).into()];
        if extra > 0 {
            // a line fewer: looser lines, which a tolerance of 200 allows
            ways.push(Self::breaking(from, total, 4, 600.0, 150.0).into());
            // a line more: lines that are tighter than they should be
            ways.push(Self::breaking(from, total, 2, 900.0, 300.0).into());
        }
        ways
    }

    fn content_extent(&mut self, _root: BoxRef, _inline: f32) -> f64 {
        unimplemented!()
    }

    fn extent_in(&mut self, _root: BoxRef, _node: NodeRef, _inline: f32) -> f64 {
        unimplemented!()
    }

    fn lines_in(&mut self, _root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        self.lines(par, from, inline, room)
    }
}

fn ways_problem(block: f32, extra: u32) -> Problem {
    Problem::new(
        page(block),
        vec![Item::Paragraph {
            id: ParId(0),
            orphans: 1,
            widows: 1,
            avoid_inside: false,
        }],
    )
    // (the ways of the test service are made for a tolerance of 200: one has lines of badness 300)
    .with_variants(extra, 200.0)
}

#[test]
fn without_variants_a_page_has_one_way_to_break_its_paragraphs() {
    let problem = ways_problem(70.0, 0);
    let mut service = Ways { units: vec![12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let fills = kernel.candidates(&start).to_vec();
    assert!(fills.iter().all(|fill| fill.choices == ChoiceId::NONE && fill.line_demerits == 0.0));
    // 12 units in lines of 3 are four lines of 20: the pages of three lines and of all four
    assert_eq!(fills.iter().map(|fill| fill.used).collect::<Vec<_>>(), [20.0, 40.0, 60.0]);
}

#[test]
fn with_variants_a_page_is_listed_for_every_way_that_fits() {
    let problem = ways_problem(70.0, 1);
    let mut service = Ways { units: vec![12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let fills = kernel.candidates(&start).to_vec();
    // the first way has four lines, which do not fit; the second has three lines (four units
    // each), and the whole paragraph is on the page. The third has lines that are too bad.
    let whole: Vec<_> = fills.iter().filter(|fill| kernel.is_end(fill.end)).collect();
    assert_eq!(whole.len(), 1, "{fills:?}");
    assert_eq!(whole[0].used, 60.0);
    assert_ne!(whole[0].choices, ChoiceId::NONE);
    assert_eq!(&*kernel.choices(whole[0].choices), &[Choice { item: 0, variant: 1 }]);
    // its lines have the demerits of the way, three lines of 600, above those of the first three
    // lines of the first way, which are 100 each
    assert_eq!(whole[0].line_demerits, 1500.0);
    assert_eq!(whole[0].line_extent, 20.0);
    // a page that ends in the paragraph has the demerits that its lines have above the first way:
    // none for the pages of the first way
    let cut: Vec<_> = fills.iter().filter(|fill| !kernel.is_end(fill.end)).collect();
    assert!(!cut.is_empty());
    assert!(cut.iter().any(|fill| fill.line_demerits > 0.0));
    assert!(cut.iter().any(|fill| fill.line_demerits == 0.0));
    // the ways are listed with a page of the same room only once: of two ways that use the same
    // room, the one with the least demerits
    let mut seen = vec![];
    for fill in &fills {
        assert!(!seen.contains(&(fill.end, (fill.used * 64.0).round() as i64, fill.choices)));
        seen.push((fill.end, (fill.used * 64.0).round() as i64, fill.choices));
    }
}

#[test]
fn a_tolerance_keeps_the_ways_with_lines_that_are_too_bad_out() {
    // with a looser tolerance the third way, with a line more, is a way, too
    let problem = ways_problem(500.0, 1).with_variants(1, 400.0);
    let mut service = Ways { units: vec![12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let used: Vec<f32> = kernel
        .candidates(&start)
        .to_vec()
        .iter()
        .filter(|fill| kernel.is_end(fill.end))
        .map(|fill| fill.used)
        .collect();
    // four lines of three units, three of four, six of two (in the order of the service's ways)
    assert_eq!(used, [80.0, 60.0, 120.0]);
    let problem = ways_problem(500.0, 1);
    let mut service = Ways { units: vec![12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let used: Vec<f32> = kernel
        .candidates(&start)
        .to_vec()
        .iter()
        .filter(|fill| kernel.is_end(fill.end))
        .map(|fill| fill.used)
        .collect();
    assert_eq!(used, [80.0, 60.0]);
}

#[test]
fn the_exact_solver_takes_a_way_to_break_a_paragraph_that_fits_a_page() {
    // the paragraph has four lines of 20 and the page 70: the first way needs two pages, the
    // second has three lines and fits, with the lines that are looser
    for (extra, pages) in [(0, 2), (1, 1)] {
        let problem = ways_problem(70.0, extra);
        let mut service = Ways { units: vec![12] };
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        assert_eq!(solution.pages.len(), pages, "extra {extra}");
        let fills = kernel.realize(&solution).expect("the solution is valid");
        assert_eq!(fills.len(), pages);
        if extra == 1 {
            assert_eq!(&*kernel.choices(fills[0].choices), &[Choice { item: 0, variant: 1 }]);
            assert_eq!(solution.choices, [fills[0].choices]);
        } else {
            assert!(solution.choices.is_empty());
        }
    }
}

#[test]
fn a_solution_names_the_ways_that_it_breaks_its_paragraphs() {
    let problem = ways_problem(70.0, 1);
    let mut service = Ways { units: vec![12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    assert!(kernel.realize(&solution).is_ok());
    // another way for the page is a page too: the first way does not fit it, though
    let wrong = Solution {
        choices: vec![ChoiceId::NONE],
        pages: solution.pages.clone(),
    };
    assert_eq!(kernel.realize(&wrong), Err(Invalid::NotACandidate { page: 0 }));
}

#[test]
fn the_rest_of_a_paragraph_after_a_cut_chooses_among_ways_of_its_own() {
    // a page of 40 holds two lines: the paragraph is cut after two lines, and the rest of it is
    // broken from the cut, in ways of its own
    let problem = ways_problem(40.0, 1);
    let mut service = Ways { units: vec![12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let first: Vec<_> = kernel.candidates(&start).to_vec();
    let two_lines = first.iter().find(|fill| fill.used == 40.0).expect("a page of two lines");
    let next = kernel.next_page(&start, two_lines).expect("the paragraph goes on");
    let rest = kernel.candidates(&next).to_vec();
    // from the cut after six units, the rest is six units: two lines of three, or of four and two
    assert!(rest.iter().any(|fill| kernel.is_end(fill.end)));
    assert!(rest.iter().any(|fill| fill.line_demerits > 0.0));
    assert!(rest.iter().any(|fill| fill.line_demerits == 0.0));
}

#[test]
fn a_page_pays_only_for_the_lines_that_are_worse_than_those_of_the_first_way() {
    // a document in which a paragraph has other ways to break it is not paginated differently if
    // the pages take the first way: the lines of a page that has more of them do not cost more
    let problem = ways_problem(1000.0, 1);
    let mut service = Ways { units: vec![12, 12, 12] };
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let fills = kernel.candidates(&start).to_vec();
    let first_way = fills.iter().filter(|fill| fill.choices == ChoiceId::NONE).collect::<Vec<_>>();
    assert!(!first_way.is_empty());
    assert!(first_way.iter().all(|fill| fill.line_demerits == 0.0), "{first_way:?}");
}

/// The pages of a flow with floats: the items of the floats that every page shows, and how much
/// of the page the floats take, and the number of items of the flow that the page ends in front of.
fn solve_floats(flow: GalleyFlow, block_size: f32) -> Vec<(Vec<usize>, f32, usize)> {
    let (problem, mut service) = flow.finish(page(block_size));
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let fills = kernel.realize(&solution).expect("the solution of the exact solver is valid");
    fills
        .iter()
        .map(|fill| {
            let placed = kernel.floats(fill.placed).to_vec();
            let end = kernel.position(fill.end).item();
            (placed, fill.floats_used, end)
        })
        .collect()
}

#[test]
fn a_float_that_fits_takes_room_on_the_page_where_it_is_called_for() {
    let mut flow = GalleyFlow::new();
    flow.content(30.0).float(20.0, FloatSide::Top).content(30.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let fills = kernel.candidates(&start).to_vec();
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].used, 80.0);
    assert_eq!(fills[0].floats_used, 20.0);
    assert_eq!(&*kernel.floats(fills[0].placed), &[1]);
    assert_eq!(fills[0].carry, FloatList::NONE);
    assert!(!fills[0].overflow);
}

#[test]
fn the_text_that_follows_a_float_has_the_room_that_the_float_leaves() {
    // the float takes room from the second box, too: it does not fit next to it
    let mut flow = GalleyFlow::new();
    flow.content(30.0).float(40.0, FloatSide::Bottom).break_(ALLOWED).content(40.0).break_(ALLOWED).content(40.0);
    let (problem, mut service) = flow.finish(page(100.0));
    let mut kernel = Kernel::new(&problem, &mut service);
    let start = kernel.first_page();
    let used: Vec<f32> = kernel.candidates(&start).to_vec().iter().map(|fill| fill.used).collect();
    // (the page can end at both breaks, and it is full with the second box and the float)
    assert_eq!(used, [70.0, 110.0].iter().copied().take_while(|&used| used <= 100.0).collect::<Vec<_>>());
}

#[test]
fn a_float_that_does_not_fit_waits_for_the_next_page_and_the_text_goes_on() {
    let mut flow = GalleyFlow::new();
    // items: 0 box, 1 float, 2 break, 3 box, 4 break, 5 box
    flow.content(60.0)
        .float(50.0, FloatSide::Top)
        .break_(BreakKind::Forced)
        .content(40.0)
        .break_(BreakKind::Forced)
        .content(30.0);
    let pages = solve_floats(flow, 100.0);
    // the float is on the second page, in front of the text that is there
    assert_eq!(pages, [(vec![], 0.0, 3), (vec![1], 50.0, 5), (vec![], 0.0, 6)]);
}

#[test]
fn floats_keep_their_order() {
    let mut flow = GalleyFlow::new();
    // the second float would fit on the first page, but the first one waits
    flow.content(60.0)
        .float(50.0, FloatSide::Top)
        .float(10.0, FloatSide::Top)
        .break_(BreakKind::Forced)
        .content(10.0);
    let pages = solve_floats(flow, 100.0);
    assert_eq!(pages, [(vec![], 0.0, 4), (vec![1, 2], 60.0, 5)]);
}

#[test]
fn a_float_that_is_too_big_to_share_a_page_with_text_gets_a_page_of_its_own() {
    let mut flow = GalleyFlow::new();
    // 90 is more than the part of the page that floats take next to text
    flow.content(10.0).float(90.0, FloatSide::Top).break_(BreakKind::Forced).content(10.0);
    let pages = solve_floats(flow, 100.0);
    // the page of floats ends where it starts: in front of the second box
    assert_eq!(pages, [(vec![], 0.0, 3), (vec![1], 90.0, 3), (vec![], 0.0, 4)]);
}

#[test]
fn floats_that_wait_at_the_end_of_the_document_get_pages() {
    let mut flow = GalleyFlow::new();
    flow.content(60.0).float(50.0, FloatSide::Top).float(50.0, FloatSide::Bottom);
    let pages = solve_floats(flow, 100.0);
    // (both are too big for the page with the text, and together they fill one page)
    assert_eq!(pages, [(vec![], 0.0, 3), (vec![1, 2], 100.0, 3)]);
}

#[test]
fn a_float_is_placed_on_the_page_where_the_solver_ends_the_page_before_it() {
    // with a break in front of the float the page that has it is the next one, and the text
    // that comes before it need not leave room for it
    let mut flow = GalleyFlow::new();
    flow.content(80.0).break_(ALLOWED).float(30.0, FloatSide::Top).content(60.0);
    let pages = solve_floats(flow, 100.0);
    assert_eq!(pages, [(vec![], 0.0, 2), (vec![2], 30.0, 4)]);
}

#[test]
fn a_page_that_ends_in_a_hyphen_costs_room_where_its_limit_is_about_it() {
    use crate::HyphenLimit;
    let fill = PageFill {
        end: BreakToken(1),
        spec: PageSpec { inline_size: 0.0, block_size: 100.0 },
        kind: PageKind::Left,
        index: 0,
        used: 100.0,
        room_beside: 0.0,
        end_kind: ALLOWED,
        orphan_violation: false,
        widow_violation: false,
        overflow: false,
        passed_breaks: 0,
        floats_left: false,
        hyphen_end: HyphenLimit::None,
        hyphen_extent: 20.0,
        line_demerits: 0.0,
        line_extent: 0.0,
        choices: ChoiceId::NONE,
        floats_used: 0.0,
        footnote_policy_violations: 0,
        footnote_start_delay: 0,
        footnote_penalty: 0,
        end_margin: 0.0,
        repeated: 0.0,
        placed: FloatList::NONE,
        carry: FloatList::NONE,
    };
    let ltr = CssObjective::default();
    let rtl = CssObjective { rtl: true, ..CssObjective::default() };
    let free = ltr.page_cost(&fill, false).unwrap();
    assert_eq!(free.slack, 0);
    // `HYPHEN_END_LINES` lines of 20 px
    let costly = CssCost { slack: CssCost::slack_of(CssObjective::HYPHEN_END_LINES * 20.0), ..free };
    let ending = |limit, kind| PageFill { hyphen_end: limit, kind, ..fill };
    // no limit, no cost
    assert_eq!(ltr.page_cost(&ending(HyphenLimit::None, PageKind::Left), false), Some(free));
    // the page and column limits are about every page
    for kind in [PageKind::First, PageKind::Left, PageKind::Right] {
        assert_eq!(ltr.page_cost(&ending(HyphenLimit::Page, kind), false), Some(costly), "{kind:?}");
        assert_eq!(ltr.page_cost(&ending(HyphenLimit::Column, kind), false), Some(costly), "{kind:?}");
    }
    // the spread limit is about the pages at the end of a spread: the right pages and the first
    // page, which is alone, and in a document from right to left the left pages
    assert_eq!(ltr.page_cost(&ending(HyphenLimit::Spread, PageKind::Left), false), Some(free));
    assert_eq!(ltr.page_cost(&ending(HyphenLimit::Spread, PageKind::Right), false), Some(costly));
    assert_eq!(ltr.page_cost(&ending(HyphenLimit::Spread, PageKind::First), false), Some(costly));
    assert_eq!(rtl.page_cost(&ending(HyphenLimit::Spread, PageKind::Left), false), Some(costly));
    assert_eq!(rtl.page_cost(&ending(HyphenLimit::Spread, PageKind::Right), false), Some(free));
    // ending a line early (20 px of room) is cheaper than the hyphen
    assert!(CssCost::slack_of(20.0) < costly.slack);
    // a column is taller by the room, but only if the limit is about columns
    let column = |limit| ColumnCost::of(&PageFill { used: 50.0, ..ending(limit, PageKind::Left) }, CssObjective::LINE_TOLERANCE).height;
    assert_eq!(column(HyphenLimit::None), 50.0);
    assert_eq!(column(HyphenLimit::Page), 50.0);
    assert_eq!(column(HyphenLimit::Spread), 50.0);
    assert_eq!(column(HyphenLimit::Column), 50.0 + CssObjective::HYPHEN_END_LINES * 20.0);
}

#[test]
fn only_the_last_column_of_a_fragment_is_at_the_end_of_a_page() {
    use crate::HyphenLimit;
    let fill = |limit, index| PageFill {
        hyphen_end: limit,
        index,
        // (a column of a fragment is a page of any kind: the first one is a `First` page)
        kind: if index == 0 { PageKind::First } else { PageKind::Left },
        hyphen_extent: 20.0,
        ..PageFill {
            end: BreakToken(1),
            spec: PageSpec { inline_size: 0.0, block_size: 100.0 },
            kind: PageKind::Left,
            index: 0,
            used: 100.0,
            room_beside: 0.0,
            end_kind: ALLOWED,
            orphan_violation: false,
            widow_violation: false,
            overflow: false,
            passed_breaks: 0,
            floats_left: false,
            hyphen_end: HyphenLimit::None,
            hyphen_extent: 0.0,
            line_demerits: 0.0,
            line_extent: 0.0,
            choices: ChoiceId::NONE,
            floats_used: 0.0,
            footnote_policy_violations: 0,
            footnote_start_delay: 0,
            footnote_penalty: 0,
            end_margin: 0.0,
            repeated: 0.0,
            placed: FloatList::NONE,
            carry: FloatList::NONE,
        }
    };
    let room = |objective: &CssObjective, limit, index| objective.hyphen_room(&fill(limit, index));
    let line = CssObjective::HYPHEN_END_LINES * 20.0;
    // three columns
    let columns = CssObjective { columns: Some(3), ..CssObjective::default() };
    for index in 0..3 {
        assert_eq!(room(&columns, HyphenLimit::None, index), 0.0);
        // a column break is the one that `column` is about
        assert_eq!(room(&columns, HyphenLimit::Column, index), line, "column, column {index}");
    }
    // the page and the spread are about the end of the last column, which is the end of the page
    for limit in [HyphenLimit::Page, HyphenLimit::Spread] {
        assert_eq!(room(&columns, limit, 0), 0.0, "{limit:?}");
        assert_eq!(room(&columns, limit, 1), 0.0, "{limit:?}");
        assert_eq!(room(&columns, limit, 2), line, "{limit:?}");
    }
    // pages that are not columns: the limit of the page is about every page, and the number is
    // not what tells which one is at the end
    let pages = CssObjective::default();
    for index in 0..3 {
        assert_eq!(room(&pages, HyphenLimit::Page, index), line);
    }
}

/// The heights (in lines of 10) of the columns of a fragment in 2 or 3 columns of 10 lines, for a
/// paragraph of 60 lines in which the lines `marks` (counted from 0) end in a hyphen with `limit`.
fn hyphenated_columns(limit: crate::HyphenLimit, columns: usize, marks: &[u32]) -> Vec<u32> {
    let mut inner = GalleyFlow::new();
    let limits: Vec<_> = (0..60).map(|line| if marks.contains(&line) { limit } else { crate::HyphenLimit::None }).collect();
    inner.hyphenated_paragraph(&[10.0; 60], &limits, 1, 1);
    let (problem, mut service) = inner.finish(page(100.0));
    let mut plan = FragmentPlan::default();
    let content = Content { items: &problem.items, repeats: &[], numbering: &Numbering::new(&problem.items, |_| 0) };
    let room = ColumnRoom::Fragment { available: 100.0, fresh: 100.0, bottom: 0.0, page_breaks: true };
    let of_columns = Columns { count: columns, inline: 300.0, fill: ColumnFill::Auto, in_turn: false, footnote_area: None };
    plan_columns(&mut service, content, of_columns, None, room, Variants::default(), &mut plan);
    assert_eq!(plan.columns.len(), columns);
    plan.used.iter().map(|&used| (used / 10.0).round() as u32).collect()
}

#[test]
fn a_column_that_ends_in_a_hyphen_is_shortened_by_the_limit_that_is_about_columns() {
    use crate::HyphenLimit;
    // nothing is avoided without a limit: the columns are full
    assert_eq!(hyphenated_columns(HyphenLimit::None, 2, &[9, 19]), [10, 10]);
    // `column` is about every column break (and `always` is the same for the columns): the first
    // column is a line short, and the second begins with the line after it
    assert_eq!(hyphenated_columns(HyphenLimit::Column, 2, &[9]), [9, 10]);
    assert_eq!(hyphenated_columns(HyphenLimit::Column, 3, &[9, 19]), [9, 10, 10]);
}

#[test]
fn the_end_of_a_column_that_is_not_the_last_is_not_the_end_of_a_page() {
    use crate::HyphenLimit;
    // the break between the columns is not a page break: the first columns stay full
    for limit in [HyphenLimit::Page, HyphenLimit::Spread] {
        assert_eq!(hyphenated_columns(limit, 2, &[9]), [10, 10], "{limit:?}");
        assert_eq!(hyphenated_columns(limit, 3, &[9, 19]), [10, 10, 10], "{limit:?}");
    }
}

#[test]
fn the_end_of_the_last_column_is_the_end_of_the_page_for_the_page_and_the_spread() {
    use crate::HyphenLimit;
    for limit in [HyphenLimit::Page, HyphenLimit::Spread, HyphenLimit::Column] {
        // the lines that end the last column of 2 and of 3 columns end in a hyphen: a column is a
        // line shorter, or more
        let two: u32 = hyphenated_columns(limit, 2, &[19]).iter().sum();
        assert!(two < 20, "{limit:?}: {two} lines");
        let three: u32 = hyphenated_columns(limit, 3, &[29]).iter().sum();
        assert!(three < 30, "{limit:?}: {three} lines");
    }
}

#[test]
fn a_page_is_as_high_as_the_floats_beside_its_text_reach() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0).beside(false, 50.0, 5.0).break_(ALLOWED).content(20.0).break_(ALLOWED).content(40.0);
    // the text goes on beside the float: 10 + 20, and then 40 more, which is below the float
    let found = fills(flow.clone(), 100.0, START);
    assert_eq!(used(&found), [60.0, 60.0, 70.0]);
    assert_eq!(found[0].end_margin, 5.0);
    assert_eq!(used(&fills(flow, 65.0, START)), [60.0, 60.0]);
}

#[test]
fn the_margin_box_of_a_float_has_to_be_on_the_page() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0).break_(ALLOWED).beside(false, 50.0, 5.0).break_(ALLOWED).content(20.0);
    assert_eq!(used(&fills(flow.clone(), 65.0, START)), [10.0, 60.0, 60.0]);
    // the float goes to the next page with its margin
    assert_eq!(used(&fills(flow.clone(), 64.0, START)), [10.0]);
    // (it is at the top of that page, so it is there although the margin has no room)
    let found = fills(flow, 52.0, Position::Item(2));
    assert_eq!(used(&found), [50.0, 50.0]);
    assert!(found.iter().all(|fill| !fill.overflow));
}

#[test]
fn the_empty_room_beside_a_float_costs_as_much_as_the_room_below_it() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0).beside(false, 50.0, 0.0).break_(ALLOWED).content(20.0).break_(ALLOWED).content(40.0);
    // (the floats of the galley have no width: all of the room beside them is empty)
    let found = fills(flow, 100.0, START);
    assert_eq!(found.iter().map(|fill| (fill.used, fill.room_beside)).collect::<Vec<_>>(), [(60.0, 50.0), (60.0, 30.0), (70.0, 0.0)]);
    let cost = |fill| CssObjective::default().page_cost(fill, false).unwrap().slack;
    assert_eq!(cost(&found[0]), CssCost::slack_of(90.0));
    assert_eq!(cost(&found[1]), CssCost::slack_of(70.0));
}

#[test]
fn a_box_is_only_below_the_floats_that_are_on_its_page() {
    // the second float clears the first one, and so does the last box
    let mut flow = GalleyFlow::new();
    flow.beside(false, 50.0, 0.0).content(10.0).break_(ALLOWED);
    flow.beside(true, 50.0, 0.0).break_(ALLOWED).clear().content(10.0);
    assert_eq!(used(&fills(flow.clone(), 200.0, START)), [50.0, 100.0, 110.0]);
    // (a page that starts behind the first float has the second one at its top)
    assert_eq!(used(&fills(flow, 200.0, Position::Item(6))), [50.0, 60.0]);
}

#[test]
fn text_goes_on_beside_a_float_that_is_taller_than_the_page() {
    let mut flow = GalleyFlow::new();
    flow.beside(false, 50.0, 0.0).break_(ALLOWED).content(10.0).break_(ALLOWED).content(20.0).break_(ALLOWED).content(20.0);
    let found = fills(flow, 40.0, START);
    assert_eq!(used(&found), [50.0; 3]);
    assert!(found.iter().all(|fill| fill.overflow));
}

// Footnotes: the search that leaves out what cannot be a part of the best pagination.

/// A layout service with footnotes, whose notes can be cut after each of their lines, and with a
/// second way to break every paragraph.
struct Notes {
    galley: GalleyService,
    /// By paragraph: the number of lines up to the one with the call, the note, and its policy.
    calls: HashMap<u32, Vec<(u32, crate::FootnoteCall)>>,
    /// The lines of every note.
    notes: Vec<Vec<f64>>,
    /// The content of every container.
    containers: Vec<Vec<Item>>,
    /// The notes that wait for the columns of a container that is asked about on its own.
    lists: NoteLists,
}

/// The boxes of the notes are not the ones of the floats of the galley.
const NOTES: u32 = 1000;

impl Notes {
    fn calls_between(&self, par: ParId, from: Option<Cut>, to: Option<Cut>) -> impl Iterator<Item = crate::FootnoteCall> + '_ {
        let (from, to) = (from.map_or(0, |cut| cut.0), to.map_or(u32::MAX, |cut| cut.0));
        let calls = self.calls.get(&par.0).map_or(&[][..], |calls| calls);
        calls.iter().filter(move |&&(line, _)| from < line && line <= to).map(|&(_, call)| call)
    }
}

impl LayoutService for Notes {
    fn extent(&mut self, node: NodeRef, inline: f32) -> f64 {
        self.galley.extent(node, inline)
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, inline: f32, room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        self.galley.lines(par, from, inline, room)
    }

    /// The other ways have lines of another height, so that they are longer or shorter without having
    /// other cuts.
    fn variants(&mut self, par: ParId, from: Option<Cut>, inline: f32, room: &[crate::PlacedFloat], extra: u32) -> Vec<std::rc::Rc<[ParLine]>> {
        let lines = self.lines(par, from, inline, room);
        if extra == 0 || !self.has_variants(par) {
            return vec![lines];
        }
        let other = |more: f64, demerits: f64| lines.iter().map(|line| ParLine { extent: line.extent + more, demerits, ..*line }).collect();
        vec![lines.clone(), other(0.004, 900.0), other(5.0, 400.0), other(-5.0, 1600.0)]
    }

    fn has_variants(&mut self, par: ParId) -> bool {
        par.0 % 3 > 0
    }

    fn footnote_calls(&self, par: ParId, from: Option<Cut>, to: Option<Cut>) -> Vec<crate::FootnoteCall> {
        self.calls_between(par, from, to).collect()
    }

    fn container_footnote_calls(&mut self, container: BoxRef, from: Option<ContainerCut>, to: Option<ContainerCut>, scope: crate::Scope) -> Vec<crate::FootnoteCall> {
        let mut found = vec![];
        // (the calls of a row are the ones of its lanes)
        if let Some(lanes) = self.galley.lanes(container).map(<[BoxRef]>::to_vec) {
            let from = self.galley.lane_cuts(container, from);
            let ends = to.map_or(vec![LaneCut::End; lanes.len()], |to| self.galley.lane_cuts(container, Some(to)));
            for (lane, (from, end)) in lanes.into_iter().zip(from.into_iter().zip(ends)).filter(|(_, (from, end))| from != end) {
                found.extend(self.container_footnote_calls(lane, from.goes_on_at(), if end == LaneCut::End { None } else { end.goes_on_at() }, scope));
            }
            return found;
        }
        for (index, item) in self.containers[container.0 as usize].iter().enumerate() {
            let Item::Paragraph { id, .. } = *item else { continue };
            let index = index as u32;
            if from.is_some_and(|from| index < from.item) || to.is_some_and(|to| index > to.item || (index == to.item && to.cut.is_none())) {
                continue;
            }
            let cut_in = |cut: Option<ContainerCut>| cut.filter(|cut| cut.item == index).and_then(|cut| cut.cut);
            found.extend(self.calls_between(id, cut_in(from), cut_in(to)));
        }
        found
    }

    fn take_notes(&mut self, cut: ContainerCut) -> (Vec<PendingNote>, ContainerCut) {
        self.lists.take(cut, |_| true)
    }

    fn leave_notes(&mut self, cut: ContainerCut, notes: &[PendingNote]) -> ContainerCut {
        self.lists.leave(cut, notes)
    }

    fn footnote_part(&mut self, note: BoxRef, start: Position, _: f32, available: f64, force: bool) -> Option<crate::FootnotePart> {
        let lines = &self.notes[(note.0 - NOTES) as usize];
        let first = match start {
            Position::InParagraph { cut, .. } => cut.0 as usize,
            _ => 0,
        };
        let mut best = None;
        let mut used = 0.0;
        for (line, extent) in lines.iter().enumerate().skip(first) {
            used += extent;
            if used > available && !(force && best.is_none()) {
                break;
            }
            let end = (line + 1 < lines.len()).then_some(Position::InParagraph { item: 0, cut: Cut(line as u32 + 1) });
            best = Some(crate::FootnotePart { end, used });
        }
        best
    }

    fn place_float(&mut self, scope: crate::Scope, node: BoxRef, placed: &[crate::PlacedFloat], at: f64) -> crate::PlacedFloat {
        self.galley.place_float(scope, node, placed, at)
    }

    fn place_box(&mut self, scope: crate::Scope, node: BoxRef, placed: &[crate::PlacedFloat], at: f64) -> crate::PlacedBox {
        self.galley.place_box(scope, node, placed, at)
    }

    fn float_extent(&mut self, float: BoxRef, inline: f32) -> f64 {
        self.galley.float_extent(float, inline)
    }

    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64 {
        self.galley.content_extent(root, inline)
    }

    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        self.galley.extent_in(root, node, inline)
    }

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        self.galley.lines_in(root, par, from, inline, room)
    }

    fn fragment(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: crate::Scope, room: Room) -> std::rc::Rc<[crate::Fragment]> {
        self.galley.fragment(container, from, scope, room)
    }
}

/// What a random flow with footnotes has beside paragraphs, boxes and breaks.
#[derive(Debug, Copy, Clone, Default)]
struct With {
    floats: bool,
    beside: bool,
    containers: bool,
    negative: bool,
    variants: bool,
    sides: bool,
    rows: bool,
}

/// A flow with many footnotes, and what it was made with.
fn random_notes(rng: &mut Rng, with: With) -> (Problem, Notes) {
    let mut flow = GalleyFlow::new();
    let mut calls: HashMap<u32, Vec<(u32, crate::FootnoteCall)>> = HashMap::new();
    let mut notes: Vec<Vec<f64>> = vec![];
    let mut paragraphs = 0u32;
    let policy = rng.next(4);
    let frequent = 1 + rng.next(3);
    let long = 1 + rng.next(9);
    let mut paragraph = |flow: &mut GalleyFlow, rng: &mut Rng| {
        let lines = 1 + rng.next(7) as usize;
        let extents: Vec<f64> = (0..lines).map(|_| 10.0).collect();
        flow.paragraph(&extents, 1 + rng.next(3) as u32, 1 + rng.next(3) as u32, rng.next(8) == 0);
        let mut called: Vec<u32> = (0..rng.next(3)).map(|_| 1 + rng.next(lines as u64) as u32).collect();
        called.retain(|_| rng.next(3) < frequent);
        called.sort_unstable();
        for line in called {
            let policy = match (policy, rng.next(3)) {
                (1, _) | (3, 0) => crate::FootnotePolicy::Line,
                (2, _) | (3, 1) => crate::FootnotePolicy::Block,
                _ => crate::FootnotePolicy::Auto,
            };
            let note = BoxRef(NOTES + notes.len() as u32);
            notes.push((0..1 + rng.next(long)).map(|_| 6.0 + rng.next(2) as f64 * 2.0).collect());
            calls.entry(paragraphs).or_default().push((line, crate::FootnoteCall { note, policy }));
        }
        paragraphs += 1;
    };
    for _ in 0..6 + rng.next(14) {
        match rng.next(12) {
            0 => drop(flow.content(10.0 * rng.next(7) as f64)),
            1 | 2 => {
                flow.gap(if with.negative { 10.0 * rng.next(16) as f64 - 90.0 } else { 5.0 * rng.next(4) as f64 });
                flow.break_(match rng.next(8) {
                    0 => BreakKind::Forced,
                    1 if with.sides => BreakKind::ForcedRight,
                    2 | 3 => BreakKind::Avoid,
                    _ => ALLOWED,
                });
            }
            3 | 4 if with.floats => drop(flow.float(20.0 + 10.0 * rng.next(6) as f64, FloatSide::Top)),
            5 if with.beside => drop(flow.beside(rng.next(2) == 0, 10.0 + 10.0 * rng.next(5) as f64, 5.0)),
            6 if with.containers => {
                // (the paragraphs of the content have the numbers behind the ones in front)
                let mut inner = GalleyFlow::new();
                let count = 1 + rng.next(4);
                for number in 0..count {
                    paragraph(&mut inner, rng);
                    if number + 1 < count {
                        inner.break_at(ALLOWED, BreakLevel::Column);
                    }
                }
                // (which can be too many for the page that the text ends on)
                if with.floats {
                    for _ in 0..rng.next(8).saturating_sub(3) {
                        inner.float(20.0 + 10.0 * rng.next(6) as f64, FloatSide::Top);
                    }
                }
                flow.container(inner, 1 + rng.next(3) as usize, ColumnFill::Balance, (0.0, 0.0));
            }
            6 | 7 if with.rows => {
                let lanes = (0..2 + rng.next(2))
                    .map(|_| {
                        let mut lane = GalleyFlow::new();
                        let count = 1 + rng.next(4);
                        for number in 0..count {
                            paragraph(&mut lane, rng);
                            if number + 1 < count {
                                lane.break_at(ALLOWED, BreakLevel::Column);
                            }
                        }
                        lane
                    })
                    .collect();
                flow.row(lanes, (0.0, 0.0));
                flow.break_(ALLOWED);
            }
            _ => {
                paragraph(&mut flow, rng);
                flow.break_(if rng.next(9) == 0 { BreakKind::Avoid } else { ALLOWED });
            }
        }
    }
    paragraph(&mut flow, rng);
    let sizes = [80.0, 100.0 + 10.0 * rng.next(4) as f32];
    let area = crate::FootnoteArea {
        inline_size: 300.0,
        overhead: 4.0,
        max_content_height: (rng.next(3) == 0).then_some(24.0),
    };
    let pages = PageTable::new(false, move |_, kind| PageSpec {
        inline_size: 300.0,
        block_size: sizes[usize::from(kind == PageKind::Left)],
    })
    .left_right_differ(with.sides)
    .with_footnote_area(move |_, _| Some(area));
    let pages = if with.sides { pages } else {
        PageTable::uniform(PageSpec { inline_size: 300.0, block_size: sizes[1] }).with_footnote_area(move |_, _| Some(area))
    };
    let (problem, galley) = flow.finish(pages);
    let problem = if with.variants { problem.with_variants(1, 10_000.0) } else { problem };
    let containers = galley.container_items().map(<[Item]>::to_vec).collect();
    (problem, Notes { galley, calls, notes, containers, lists: NoteLists::default() })
}

/// A page as the kernel that listed it knows it: where it starts, its number, what waits there, and
/// the ways to break its paragraphs.
type KnownPage = (Position, usize, Vec<(BoxRef, FloatSide)>, Vec<(BoxRef, Position)>, Vec<Choice>);

fn known_pages(kernel: &Kernel<'_>, solution: &Solution) -> Vec<KnownPage> {
    solution
        .pages
        .iter()
        .enumerate()
        .map(|(page, start)| {
            let choices = solution.choices.get(page).map_or(vec![], |&choices| kernel.choices(choices).to_vec());
            (kernel.position(start.at), start.index, kernel.float_boxes(start.carry), kernel.waiting_notes(start.carry), choices)
        })
        .collect()
}

/// The solution of a search in the whole graph of the pages, its cost, and the number of the places
/// that it found.
fn solve_whole(kernel: &mut Kernel<'_>, objective: &CssObjective) -> (Solution, CssCost, usize) {
    let mut search = crate::graph::SearchOf::<PageGraph<'_, '_>, CssCost>::default();
    let found = crate::shortest_path_in(
        &mut PageGraph::new(kernel),
        &mut search,
        objective.zero(),
        &mut |edge: &PageEdge| objective.page_cost(&edge.fill, edge.last),
        &mut |so_far, page, edge| objective.combine(so_far, page, edge.index),
    );
    assert!(found);
    let mut solution = Solution::new(search.nodes().to_vec());
    if search.edges().iter().any(|edge| edge.fill.choices != ChoiceId::NONE) {
        solution.choices.extend(search.edges().iter().map(|edge| edge.fill.choices));
    }
    // (where the last page of a fragment ends is a part of its solution)
    if kernel.is_fragment() {
        solution.pages.extend(search.end());
    }
    (solution, *search.cost().unwrap(), search.found())
}

/// The kinds of random flows with footnotes.
fn kinds_of_notes() -> [(&'static str, With); 9] {
    let plain = With::default();
    [
        ("plain", plain),
        ("floats", With { floats: true, ..plain }),
        ("beside", With { beside: true, ..plain }),
        ("containers", With { containers: true, ..plain }),
        ("negative", With { negative: true, ..plain }),
        ("variants", With { variants: true, ..plain }),
        ("sides", With { sides: true, ..plain }),
        ("all", With { floats: true, beside: true, containers: true, negative: true, variants: true, sides: true, rows: false }),
        ("rows", With { rows: true, ..plain }),
    ]
}

/// What the bounds of the search are made from: a page with notes is one of the pages without them.
#[test]
fn a_page_with_notes_ends_like_a_page_without_them_that_costs_no_more() {
    let mut rng = Rng(0x5851_f42d_4c95_7f2d);
    let objective = CssObjective::default();
    for (name, with) in kinds_of_notes() {
        let (mut pages, mut incomplete) = (0, 0);
        for number in 0..250 {
            let (problem, mut service) = random_notes(&mut rng, with);
            let mut kernel = Kernel::new(&problem, &mut service);
            // some of the places that a search of all places gets to
            let mut starts = vec![kernel.first_page()];
            let mut known: std::collections::HashSet<_> = starts.iter().map(|start| (start.at, start.carry, kernel.kind(start.index))).collect();
            for _ in 0..60 {
                if starts.is_empty() {
                    break;
                }
                let start = starts.swap_remove(rng.next(starts.len() as u64) as usize);
                let with_notes = kernel.candidates(&start).to_vec();
                let floats = kernel.split_waiting(start.carry).0;
                if !kernel.candidates_without_notes(&PageStart { carry: floats, ..start }) {
                    incomplete += 1;
                } else {
                    let without = kernel.listed().to_vec();
                    for fill in &with_notes {
                        // (a page of notes ends where it starts)
                        let (body, waiting) = (kernel.split_waiting(fill.placed).0, kernel.split_waiting(fill.carry).0);
                        if fill.end == start.at && waiting == floats {
                            continue;
                        }
                        pages += 1;
                        let cost = objective.page_cost(fill, false).unwrap();
                        let least = |fill: &PageFill| objective.without_notes(&objective.page_cost(fill, false).unwrap()).unwrap();
                        assert!(
                            without.iter().any(|other| other.end == fill.end && other.carry == waiting && least(other) <= cost),
                            "{name} {number}: from {:?} to {:?} with {body:?}, {cost:?}: {:?}",
                            kernel.position(start.at),
                            kernel.position(fill.end),
                            problem.items,
                        );
                    }
                }
                for fill in &with_notes {
                    let next = kernel.next_page(&start, fill).filter(|next| !kernel.is_final(next));
                    starts.extend(next.filter(|next| known.insert((next.at, next.carry, kernel.kind(next.index)))));
                }
            }
        }
        println!("{name}: {pages} pages, nothing is known about {incomplete} places");
        assert!(pages > 10_000, "{name}: {pages}");
    }
}

/// A page that starts with the rest of a note has no end where there is no room for more of the note,
/// so it can go on behind content that is too long for it to a place where a negative margin makes it
/// shorter again. A page without notes ends before that.
#[test]
fn a_page_that_ends_behind_a_negative_margin_only_with_notes_is_known_to_be_left_out() {
    let mut flow = GalleyFlow::new();
    flow.paragraph(&[10.0], 1, 1, false).break_(ALLOWED);
    flow.content(90.0).break_(ALLOWED).content(30.0).break_(ALLOWED);
    flow.gap(-80.0).content(10.0).break_(ALLOWED).content(10.0);
    let area = crate::FootnoteArea { inline_size: 300.0, overhead: 4.0, max_content_height: None };
    let pages = PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 100.0 }).with_footnote_area(move |_, _| Some(area));
    let (problem, galley) = flow.finish(pages);
    let call = crate::FootnoteCall { note: BoxRef(NOTES), policy: crate::FootnotePolicy::Auto };
    let mut service = Notes { galley, calls: HashMap::from([(0, vec![(1, call)])]), notes: vec![vec![8.0; 14]], containers: vec![], lists: NoteLists::default() };
    let mut kernel = Kernel::new(&problem, &mut service);
    let first = kernel.first_page();
    let fill = kernel.candidates(&first)[0];
    let next = kernel.next_page(&first, &fill).unwrap();
    assert_eq!((kernel.position(next.at), kernel.waiting_notes(next.carry).len()), (Position::Item(2), 1));

    let ends = |kernel: &Kernel<'_>| kernel.listed().iter().map(|fill| kernel.position(fill.end)).collect::<Vec<_>>();
    kernel.candidates(&next);
    assert_eq!(ends(&kernel), [Position::Item(9), Position::Item(10)]);
    let complete = kernel.candidates_without_notes(&PageStart { carry: FloatList::NONE, ..next });
    assert_eq!(ends(&kernel), [Position::Item(4)]);
    assert!(!complete);

    let objective = CssObjective::default();
    let (expected, ..) = solve_whole(&mut kernel, &objective);
    let expected = known_pages(&kernel, &expected);
    let solution = ExactSolver::new(objective).solve(&mut kernel);
    assert_eq!(known_pages(&kernel, &solution), expected);
}

#[test]
fn a_flow_with_footnotes_gets_the_pages_that_a_search_of_all_places_finds() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for (name, with) in kinds_of_notes() {
        let count = 60;
        // (what the best paginations break, so that the test is known to be about more than room)
        let (mut waits, mut broken, mut split) = (0, 0, 0);
        for number in 0..count {
            let (problem, mut service) = random_notes(&mut rng, with);
            let objective = CssObjective::default();
            let (expected, cost) = {
                let mut kernel = Kernel::new(&problem, &mut service);
                let (solution, cost, _) = solve_whole(&mut kernel, &objective);
                (known_pages(&kernel, &solution), cost)
            };
            let mut kernel = Kernel::new(&problem, &mut service);
            let solution = ExactSolver::new(objective).solve(&mut kernel);
            assert_eq!(known_pages(&kernel, &solution), expected, "{name} {number}: {cost:?} {:?}", problem.items);
            waits += u32::from(cost.footnote_start_delay > 0);
            split += u32::from(cost.footnotes > 0);
            broken += u32::from(cost.avoided_breaks + cost.orphans_and_widows + cost.footnote_policy_violations + cost.overflows > 0);
        }
        println!("{name}: {count} flows, notes wait in {waits}, are split in {split}, rules are broken in {broken}");
        assert!(waits > 5 && broken > 5 && split > 5, "{name}: {waits} {broken} {split}");
    }
}

/// Every search finds the same pages after any other one, also the ones that small flows do not get to.
#[test]
fn the_searches_for_the_pages_with_footnotes_find_the_same_ones() {
    use crate::notes::{cheapest_pages_by, Bounds, LeavesOut::{self, *}};
    let ways: [&[LeavesOut]; 5] =
        [&[Nothing], &[Dearer, Nothing], &[Waiting(0), Nothing], &[Waiting(1), Dearer, Waiting(3), Nothing], &[Dearer, Waiting(2), Nothing]];
    let objective = CssObjective::default();
    let mut rng = Rng(4711);
    let mut bounded = 0;
    for (kind, with) in kinds_of_notes() {
        for number in 0..40 {
            let (problem, mut service) = random_notes(&mut rng, with);
            let mut kernel = Kernel::new(&problem, &mut service);
            let (expected, cost, all) = solve_whole(&mut kernel, &objective);
            let mut bounds = Bounds::default();
            for searches in ways {
                let mut search = crate::graph::SearchOf::<PageGraph<'_, '_>, CssCost>::default();
                assert!(cheapest_pages_by(searches, &mut kernel, &objective, &mut search, &mut bounds));
                assert_eq!(search.cost(), Some(&cost), "{kind} {number} by {searches:?}");
                assert_eq!(search.nodes(), expected.pages, "{kind} {number} by {searches:?}");
                assert!(search.found() <= all);
                bounded += u32::from(searches[0] == Dearer && search.found() < all);
            }
        }
    }
    // (the cheapest way to every place is a pagination that leaves out much of the graph)
    assert!(bounded > 300, "{bounded}");
}

/// The columns of a fragment are the ones that a search of all places finds, for the same reason. (Two
/// kernels, as the first search also numbers the places that it finds.)
#[test]
fn a_fragment_gets_the_columns_that_a_search_of_all_places_finds() {
    let mut rng = Rng(20260);
    let (mut looked_at, mut several, mut broken) = (0, 0, 0);
    for (kind, with) in kinds_of_notes() {
        for number in 0..250 {
            let (problem, mut service, columns) = random_columns(&mut rng, with);
            let objective = CssObjective { columns: Some(columns), ..CssObjective::default() };
            let mut kernel = Kernel::new(&problem, &mut service);
            let (expected, cost, _) = solve_whole(&mut kernel, &objective);
            let expected = known_pages(&kernel, &expected);
            drop(kernel);
            let mut kernel = Kernel::new(&problem, &mut service);
            let solution = ExactSolver::new(objective).solve(&mut kernel);
            assert_eq!(known_pages(&kernel, &solution), expected, "{kind} {number} in {columns} columns");
            looked_at += 1;
            several += u32::from(cost.pages > 2);
            broken += u32::from(cost.orphans_and_widows + cost.avoided_breaks + cost.overflows > 0);
        }
    }
    assert!(looked_at == 2250 && several > 600 && broken > 200, "{several} {broken}");
}

/// The columns of a fragment, or of all of a flow, from a random place on. The content of the columns of
/// a document calls for no notes (the page has them), so half of the flows have none.
fn random_columns(rng: &mut Rng, with: With) -> (Problem, Notes, usize) {
    let (problem, mut service) = random_notes(rng, with);
    if rng.next(2) == 0 {
        service.calls.clear();
    }
    let columns = 1 + rng.next(5) as usize;
    let mut problem = problem.with_page_limit(columns).with_level(BreakLevel::Column).with_page_breaks();
    if rng.next(3) > 0 {
        // (as the columns of a document are)
        problem.pages = PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 80.0 + 10.0 * rng.next(6) as f32 });
    }
    for item in &mut problem.items {
        if let Item::Break { level, .. } = item {
            *level = if rng.next(3) == 0 { BreakLevel::Page } else { BreakLevel::Column };
        }
    }
    if rng.next(4) > 0 {
        problem = problem.as_fragment();
    }
    if rng.next(3) == 0 {
        // a place where a column of the flow ends
        let start = {
            let mut kernel = Kernel::new(&problem, &mut service);
            let first = kernel.first_page();
            let fills = kernel.candidates(&first).to_vec();
            kernel.position(fills[rng.next(fills.len() as u64) as usize].end)
        };
        if start.item() < problem.items.len() {
            problem = problem.starting_at(start);
        }
    }
    (problem, service, columns)
}

/// The least number of pages, whatever they break.
struct FewestPages;

impl Objective for FewestPages {
    type Cost = u32;

    fn zero(&self) -> u32 {
        0
    }

    fn page_cost(&self, _: &PageFill, _: bool) -> Option<u32> {
        Some(1)
    }

    fn combine(&self, so_far: &u32, page: &u32, _: usize) -> u32 {
        so_far + page
    }
}

/// The number of columns that the search counts on is one that every way to fill them has.
#[test]
fn columns_are_at_least_as_many_as_the_height_of_the_content_takes() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let (mut several, mut known, mut exact) = (0, 0, 0);
    for (kind, with) in kinds_of_notes() {
        for number in 0..250 {
            let (problem, mut service, columns) = random_columns(&mut rng, with);
            let mut kernel = Kernel::new(&problem, &mut service);
            let least = kernel.least_pages();
            let solution = ExactSolver::new(FewestPages).solve(&mut kernel);
            let fewest = solution.pages.len() - usize::from(kernel.is_fragment());
            assert!(least <= fewest, "{kind} {number}: {least} of {columns}, not {fewest}: {:?} {:?}", problem.start, problem.items);
            several += u32::from(fewest > 2);
            known += u32::from(least > 2);
            exact += u32::from(fewest > 2 && least == fewest);
        }
    }
    println!("{several} with more than two columns, of which {known} are known to have more, and {exact} their number");
    assert!(several > 900 && known > 250 && exact > 180, "{several} {known} {exact}");
}

/// What does not count for the number of columns that the content takes at least.
#[test]
fn the_height_of_the_content_counts_as_far_as_it_is_known() {
    let columns = |build: &dyn Fn(&mut GalleyFlow)| {
        let mut flow = GalleyFlow::new();
        build(&mut flow);
        let pages = PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 100.0 });
        let (problem, mut galley) = flow.finish(pages);
        let problem = problem.with_level(BreakLevel::Column).with_page_limit(4).as_fragment();
        Kernel::new(&problem, &mut galley).least_pages()
    };
    let paragraphs = |flow: &mut GalleyFlow, count: usize| {
        for _ in 0..count {
            flow.paragraph(&[10.0; 5], 1, 1, false).break_(ALLOWED);
        }
    };
    assert_eq!(columns(&|flow| paragraphs(flow, 2)), 1);
    assert_eq!(columns(&|flow| paragraphs(flow, 4)), 2);
    assert_eq!(columns(&|flow| paragraphs(flow, 5)), 3);
    assert_eq!(columns(&|flow| paragraphs(flow, 50)), 4);
    // the margins between the paragraphs, which can all be at the ends of columns
    let gap = |flow: &mut GalleyFlow, extent: f64| {
        paragraphs(flow, 2);
        flow.gap(extent);
        paragraphs(flow, 2);
        flow.gap(extent);
        paragraphs(flow, 1);
    };
    assert_eq!(columns(&|flow| gap(flow, 30.0)), 3);
    assert_eq!(columns(&|flow| gap(flow, -30.0)), 2);
    // a forced page break, which ends the fragment, and one between columns, which does not
    let forced = |level: BreakLevel| {
        columns(&|flow| {
            paragraphs(flow, 3);
            flow.break_at(BreakKind::Forced, level);
            paragraphs(flow, 50);
        })
    };
    assert_eq!((forced(BreakLevel::Page), forced(BreakLevel::Column)), (2, 4));
    // a float beside the text
    let beside = |flow: &mut GalleyFlow| {
        paragraphs(flow, 5);
        flow.beside(false, 20.0, 5.0);
        paragraphs(flow, 50);
    };
    assert_eq!(columns(&beside), 3);
    // a box that is higher than a column
    let high = |flow: &mut GalleyFlow| {
        paragraphs(flow, 3);
        flow.content(500.0).break_(ALLOWED);
        paragraphs(flow, 50);
    };
    assert_eq!(columns(&high), 2);
}

/// A box that is higher than a column and does not end at a break: the column ends in the paragraph
/// behind it, and the negative margin is in the next one.
#[test]
fn a_box_that_is_higher_than_a_column_does_not_count_in_front_of_a_paragraph_with_other_ways() {
    let mut flow = GalleyFlow::new();
    flow.content(150.0).paragraph(&[10.0, 10.0], 1, 1, false);
    flow.gap(-80.0).content(30.0).break_(ALLOWED);
    flow.content(50.0).break_(ALLOWED).content(50.0).break_(ALLOWED).content(40.0).break_(ALLOWED).content(0.0);
    let (problem, mut galley) = flow.finish(page(100.0));
    let problem = problem.with_level(BreakLevel::Column).with_page_limit(4).with_variants(1, 10_000.0).as_fragment();
    let mut kernel = Kernel::new(&problem, &mut galley);
    let solution = ExactSolver::new(FewestPages).solve(&mut kernel);
    let columns: Vec<_> = solution.pages.iter().map(|start| kernel.position(start.at)).collect();
    assert_eq!(columns, [START, cut(1, 1), Position::Item(problem.items.len())]);
    assert_eq!(kernel.least_pages(), 1);
}

/// The work for a page does not grow with the length of a document with footnotes.
#[test]
fn a_flow_with_footnotes_is_searched_in_a_time_that_grows_with_its_length() {
    let walks = |paragraphs: usize| {
        let mut flow = GalleyFlow::new();
        let mut calls = HashMap::new();
        let mut notes = vec![];
        for paragraph in 0..paragraphs as u32 {
            flow.paragraph(&[10.0; 7], 2, 2, false).break_(ALLOWED);
            let note = BoxRef(NOTES + paragraph);
            calls.insert(paragraph, vec![(1 + paragraph % 7, crate::FootnoteCall { note, policy: crate::FootnotePolicy::Auto })]);
            notes.push(vec![8.0; 1 + (paragraph as usize * 5) % 4]);
        }
        let area = crate::FootnoteArea { inline_size: 300.0, overhead: 4.0, max_content_height: None };
        let pages = PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 300.0 }).with_footnote_area(move |_, _| Some(area));
        let (problem, galley) = flow.finish(pages);
        let mut service = Notes { galley, calls, notes, containers: vec![], lists: NoteLists::default() };
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        assert!(solution.pages.len() > paragraphs / 5);
        kernel.walk_stats().walks
    };
    let (short, long) = (walks(60), walks(240));
    assert!(long < 5 * short, "{short} walks for 60 paragraphs and {long} for 240");
}

#[test]
fn a_break_that_no_property_is_against_gives_way_to_one_that_a_property_is_against() {
    let pages = |first: BreakKind, second: BreakKind| {
        let mut flow = GalleyFlow::new();
        flow.content(50.0).break_(first).content(60.0).break_(second).content(60.0);
        solve(flow, 120.0).1.iter().map(|page| page.used).collect::<Vec<_>>()
    };
    // (the page is fuller with the second break)
    assert_eq!(pages(BreakKind::Avoid, BreakKind::Avoid), [110.0, 60.0]);
    assert_eq!(pages(BreakKind::Unwanted, BreakKind::Avoid), [50.0, 120.0]);
    assert_eq!(pages(BreakKind::Unwanted, BreakKind::Unwanted), [110.0, 60.0]);
    // and the page is less full if there is a break that nothing is against
    assert_eq!(pages(BreakKind::Allowed, BreakKind::Unwanted), [50.0, 120.0]);
}

/// A row of one lane with `lines` lines of 10.
fn row_of_lines(flow: &mut GalleyFlow, lines: usize) {
    let mut lane = GalleyFlow::new();
    lane.paragraph(&vec![10.0; lines], 1, 1, false);
    flow.row(vec![lane], (0.0, 0.0));
}

#[test]
fn a_row_ends_where_the_box_behind_it_has_room() {
    // 10 lines fit on the page of 100, and the edge of 5 behind them does not
    let mut flow = GalleyFlow::new();
    row_of_lines(&mut flow, 10);
    flow.content(5.0);
    let (_, pages) = solve(flow, 100.0);
    assert_eq!(pages.iter().map(|page| page.used).collect::<Vec<_>>(), [90.0, 15.0]);
    // (what is behind a break can be on the next page)
    let mut flow = GalleyFlow::new();
    row_of_lines(&mut flow, 10);
    flow.break_(BreakKind::Allowed).content(5.0);
    let (_, pages) = solve(flow, 100.0);
    assert_eq!(pages.iter().map(|page| page.used).collect::<Vec<_>>(), [100.0, 5.0]);
}

#[test]
fn a_row_leaves_room_for_the_footer_that_is_repeated_behind_it() {
    let mut flow = GalleyFlow::new();
    // (the edge of the table)
    flow.content(5.0);
    row_of_lines(&mut flow, 15);
    flow.break_(BreakKind::Avoid).content(20.0);
    let (mut problem, mut service) = flow.finish(page(100.0));
    let Item::Box { node } = problem.items[3] else { panic!("the footer is a box") };
    problem.repeats = vec![Repeat { from: 0, to: 3, node, footer: true }];
    let mut kernel = Kernel::new(&problem, &mut service);
    let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
    let pages = kernel.realize(&solution).expect("the solution of the exact solver is valid");
    // 7 lines and a copy of the footer, and the 8 lines that are left with the footer itself
    assert_eq!(pages.iter().map(|page| page.used).collect::<Vec<_>>(), [95.0, 100.0]);
}

/// Boxes, and containers that are never split, which have the extent that is given here.
struct KeptWhole {
    service: GalleyService,
    extent: f64,
}

impl LayoutService for KeptWhole {
    fn extent(&mut self, node: NodeRef, inline: f32) -> f64 {
        self.service.extent(node, inline)
    }

    fn kept_whole(&mut self, _container: BoxRef, _scope: crate::Scope) -> Option<f64> {
        Some(self.extent)
    }

    fn fragment(&mut self, _: BoxRef, _: Option<ContainerCut>, _: crate::Scope, _: Room) -> std::rc::Rc<[crate::Fragment]> {
        panic!("a container that is not split has no fragments")
    }

    fn lines(&mut self, _: ParId, _: Option<Cut>, _: f32, _: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        unimplemented!()
    }

    fn lines_to(&mut self, _: ParId, _: Option<Cut>, _: Cut, _: f32, _: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        unimplemented!()
    }

    fn footnote_calls(&self, _: ParId, _: Option<Cut>, _: Option<Cut>) -> Vec<crate::FootnoteCall> {
        vec![]
    }

    fn float_extent(&mut self, _: BoxRef, _: f32) -> f64 {
        unimplemented!()
    }

    fn content_extent(&mut self, _: BoxRef, _: f32) -> f64 {
        unimplemented!()
    }

    fn extent_in(&mut self, _: BoxRef, _: NodeRef, _: f32) -> f64 {
        unimplemented!()
    }

    fn lines_in(&mut self, _: BoxRef, _: ParId, _: Option<Cut>, _: f32, _: &[crate::PlacedFloat]) -> std::rc::Rc<[ParLine]> {
        unimplemented!()
    }
}

#[test]
fn a_container_that_is_never_split_is_a_box() {
    // the pages are the ones of boxes of the same height, and no fragment is asked for
    let pages = |rows: bool| {
        let mut flow = GalleyFlow::new();
        for row in 0..7 {
            if row > 0 {
                flow.break_(BreakKind::Allowed).gap(5.0);
            }
            if rows {
                row_of_lines(&mut flow, 3);
            } else {
                flow.content(30.0);
            }
        }
        let (problem, service) = flow.finish(page(100.0));
        let mut service = KeptWhole { service, extent: 30.0 };
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        kernel.realize(&solution).expect("the solution of the exact solver is valid").iter().map(|page| page.used).collect::<Vec<_>>()
    };
    assert_eq!(pages(true), [100.0, 100.0, 30.0]);
    assert_eq!(pages(true), pages(false));
}

#[test]
fn a_container_without_calls_ends_above_the_notes_that_are_on_the_page() {
    // five lines, the first of which calls for a note of 20, and a row or a container with columns of twenty lines
    let pages = |row: bool| {
        let mut flow = GalleyFlow::new();
        flow.paragraph(&[10.0; 5], 1, 1, false).break_(ALLOWED);
        if row {
            row_of_lines(&mut flow, 20);
        } else {
            let mut inner = GalleyFlow::new();
            inner.paragraph(&[10.0; 20], 1, 1, false);
            flow.container(inner, 1, ColumnFill::Auto, (0.0, 0.0));
        }
        let area = crate::FootnoteArea { inline_size: 300.0, overhead: 4.0, max_content_height: None };
        let pages = PageTable::uniform(PageSpec { inline_size: 300.0, block_size: 100.0 }).with_footnote_area(move |_, _| Some(area));
        let (problem, galley) = flow.finish(pages);
        let call = crate::FootnoteCall { note: BoxRef(NOTES), policy: crate::FootnotePolicy::Line };
        let containers = galley.container_items().map(<[Item]>::to_vec).collect();
        let mut service = Notes { galley, calls: HashMap::from([(0, vec![(1, call)])]), notes: vec![vec![20.0]], containers, lists: NoteLists::default() };
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        kernel.realize(&solution).expect("the solution of the exact solver is valid").iter().map(|page| page.used).collect::<Vec<_>>()
    };
    // two lines have room between the paragraph and the note
    assert_eq!(pages(true), [94.0, 100.0, 80.0]);
    assert_eq!(pages(false), pages(true));
}
