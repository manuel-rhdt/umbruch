//! Rows: containers whose contents are beside each other, and are split each on its own.

use super::*;
use crate::graph::Graph;

/// A lane of boxes, with a break between them.
fn lane(boxes: &[f64]) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    for (number, &extent) in boxes.iter().enumerate() {
        if number > 0 {
            flow.break_(ALLOWED);
        }
        flow.content(extent);
    }
    flow
}

fn row(lanes: Vec<GalleyFlow>) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    flow.row(lanes, (0.0, 0.0));
    flow
}

/// The pages of the exact solver: how high each is filled, and the boxes on it by lane.
fn pages_of(flow: GalleyFlow, block_size: f32) -> (Vec<PageFill>, Vec<Vec<Vec<u32>>>) {
    let (fills, placed) = placed(flow, block_size, false);
    let mut pages: Vec<Vec<Vec<u32>>> = vec![vec![]; fills.len()];
    for (node, at) in placed.boxes {
        let page = &mut pages[at[0]];
        let lane = at.get(1).copied().unwrap_or(0);
        page.resize(page.len().max(lane + 1), vec![]);
        page[lane].push(node.0);
    }
    (fills, pages)
}

#[test]
fn a_row_that_fits_is_one_fragment_as_high_as_its_highest_lane() {
    let mut flow = GalleyFlow::new();
    flow.content(10.0).break_(ALLOWED).row(vec![lane(&[20.0, 20.0]), lane(&[30.0, 30.0]), lane(&[5.0])], (2.0, 3.0));
    flow.break_(ALLOWED).content(10.0);
    let (_, fills) = solve(flow, 100.0);
    assert_eq!(used(&fills), [85.0]);
    assert!(!fills[0].orphan_violation && !fills[0].overflow);
}

/// Every lane is filled as far as it goes, and goes on where it was cut.
#[test]
fn the_lanes_of_a_row_are_cut_each_on_its_own() {
    // 100 are three boxes of 30, and two of 40
    let (fills, pages) = pages_of(row(vec![lane(&[30.0; 7]), lane(&[40.0; 3]), lane(&[10.0])]), 100.0);
    assert_eq!(used(&fills), [90.0, 90.0, 30.0]);
    assert_eq!(pages, [vec![vec![0, 1, 2], vec![7, 8], vec![10]], vec![vec![3, 4, 5], vec![9]], vec![vec![6]]]);
}

#[test]
fn what_follows_a_row_is_below_its_highest_lane() {
    let mut flow = row(vec![lane(&[30.0; 4]), lane(&[40.0; 4])]);
    flow.break_(ALLOWED).content(20.0).break_(ALLOWED).content(20.0);
    // the first lane ends at 30 on the second page, and the other at 80
    assert_eq!(used(&solve(flow, 100.0).1), [90.0, 100.0, 20.0]);
}

/// The edges are at the start and at the end of every lane, wherever that is.
#[test]
fn every_lane_has_its_edges() {
    let mut flow = GalleyFlow::new();
    flow.row(vec![lane(&[30.0; 4]), lane(&[30.0])], (5.0, 10.0));
    // (three boxes and the edge at the top are 95, and the last one has the one at the bottom)
    assert_eq!(used(&solve(flow, 100.0).1), [95.0, 40.0]);
}

/// The other lanes go on to the end of the page, and the lane goes on on the next one.
#[test]
fn a_forced_break_in_a_lane_ends_only_that_lane() {
    let mut forced = lane(&[10.0]);
    forced.break_(BreakKind::Forced).content(20.0);
    let flow = row(vec![forced.clone(), lane(&[30.0; 5])]);
    let (fills, pages) = pages_of(flow, 100.0);
    assert_eq!(pages, [vec![vec![0], vec![2, 3, 4]], vec![vec![1], vec![5, 6]]]);
    assert_eq!(used(&fills), [90.0, 60.0]);
    // (also if the other lane has ended)
    let mut flow = row(vec![forced, lane(&[30.0])]);
    flow.break_(ALLOWED).content(10.0);
    let (fills, pages) = pages_of(flow, 100.0);
    assert_eq!(pages, [vec![vec![0], vec![2]], vec![vec![1, 3]]]);
    assert_eq!(fills[0].end_kind, BreakKind::Forced);
}

#[test]
fn a_lane_that_goes_on_on_a_right_page_takes_the_others_with_it() {
    let mut right = lane(&[10.0]);
    right.break_(BreakKind::ForcedRight).content(20.0);
    let mut forced = lane(&[10.0]);
    forced.break_(BreakKind::Forced).content(20.0);
    for lanes in [vec![right.clone(), forced.clone()], vec![forced, right]] {
        let (problem, mut service) = row(lanes).finish(page(100.0));
        let mut kernel = Kernel::new(&problem, &mut service);
        let solution = ExactSolver::new(CssObjective::default()).solve(&mut kernel);
        // (the first page is a right one, and the next is left out)
        assert_eq!(solution.pages.iter().map(|page| page.index).collect::<Vec<_>>(), [0, 2]);
    }
}

/// A lane whose next box has no room waits for the next page if it is better there, and the page is worse for it.
/// If there will not be more room, it is not made to wait.
#[test]
fn a_box_that_has_no_room_in_its_lane_waits_only_if_that_helps() {
    // 40 are left on the first page: the row starts on the next one, where all of it has room
    let mut flow = lane(&[60.0]);
    flow.break_(ALLOWED).row(vec![lane(&[10.0; 8]), lane(&[90.0])], (0.0, 0.0));
    assert_eq!(used(&solve(flow, 100.0).1), [60.0, 90.0]);
    // the row cannot be on the next page as a whole: the lane with the box waits
    let mut flow = lane(&[60.0]);
    flow.row(vec![lane(&[10.0; 8]), lane(&[90.0])], (0.0, 0.0));
    let (fills, pages) = pages_of(flow, 100.0);
    assert_eq!(used(&fills), [100.0, 90.0]);
    assert_eq!(pages[1], [vec![5, 6, 7, 8], vec![9]]);
    assert_eq!(fills.iter().map(|fill| (fill.orphan_violation, fill.overflow)).collect::<Vec<_>>(), [(true, false), (false, false)]);
    // no page has room for the box: it is on the first one
    let (fills, pages) = pages_of(row(vec![lane(&[10.0; 15]), lane(&[120.0])]), 100.0);
    assert_eq!(pages[0], [(0..10).collect(), vec![15]]);
    assert_eq!(fills.iter().map(|fill| fill.overflow).collect::<Vec<_>>(), [true, false]);
}

/// What a row breaks is what one of its lanes breaks, and a page that ends at a break in one lane is not better for it if
/// the other should not end there.
#[test]
fn a_row_ends_as_its_lanes_do() {
    let ends = |kind, level| Fragment {
        end: Some(ContainerCut::at_item(2)),
        used: 50.0,
        end_kind: kind,
        end_level: level,
        floats_left: false,
        orphan_violation: false,
        widow_violation: false,
        avoid_violation: false,
        footnotes: FootnoteCost::default(),
    };
    let row = |lanes: &[Fragment]| {
        let mut filled = RowFill::default();
        fill_row(&vec![LaneCut::Start; lanes.len()], Room::page(100.0), |lane, _| lanes[lane], &mut filled);
        let places = Places::new(&[Item::Leave; 3], |_| 0, |_| unreachable!());
        filled.fragment(&mut CutLists::default(), vec![&places; lanes.len()])
    };
    let allowed = ends(ALLOWED, BreakLevel::Column);
    let avoid = ends(BreakKind::Avoid, BreakLevel::Column);
    let column = ends(BreakKind::Forced, BreakLevel::Column);
    let forced = ends(BreakKind::Forced, BreakLevel::Page);
    let whole = Fragment { end: None, used: 70.0, ..allowed };
    let of = |fragment: Fragment| (fragment.end_kind, fragment.end_level, fragment.avoid_violation, fragment.used);
    assert_eq!(of(row(&[allowed, whole])), (ALLOWED, BreakLevel::Column, false, 70.0));
    assert_eq!(of(row(&[allowed, avoid])), (BreakKind::Avoid, BreakLevel::Column, false, 50.0));
    assert_eq!(of(row(&[column, allowed])), (BreakKind::Forced, BreakLevel::Column, false, 50.0));
    assert_eq!(of(row(&[column, forced])), (BreakKind::Forced, BreakLevel::Page, false, 50.0));
    assert_eq!(of(row(&[avoid, forced])), (BreakKind::Forced, BreakLevel::Page, true, 50.0));
    assert!(row(&[allowed, Fragment { widow_violation: true, ..whole }]).widow_violation);
    // only floats are left if that is so in every lane that goes on
    let floats = Fragment { floats_left: true, ..allowed };
    assert!(row(&[floats, whole]).floats_left && !row(&[floats, allowed]).floats_left && !row(&[whole, whole]).floats_left);
    assert_eq!(row(&[whole, whole]).end, None);
}

/// Where the row goes on is one place for every list of cuts, whatever way led there.
#[test]
fn equal_lists_of_cuts_are_one_cut() {
    let places = Places::new(&lane(&[10.0; 5]).finish(page(100.0)).0.items, |_| 0, |_| unreachable!());
    let mut lists = CutLists::default();
    let at = |item| LaneCut::At(ContainerCut::at_item(item));
    let mut cut = |lanes: [LaneCut; 2]| lists.cut(&lanes, [&places, &places]);
    let first = cut([at(2), LaneCut::Start]).unwrap();
    assert_eq!(cut([at(2), LaneCut::Start]), Some(first));
    // (the same number of places, but not the same ones)
    let (left, right) = (cut([at(2), at(4)]).unwrap(), cut([at(4), at(2)]).unwrap());
    assert_eq!(left.cut, right.cut);
    assert_ne!(left, right);
    assert!(first.cut < left.cut && left.cut < cut([at(4), LaneCut::End]).unwrap().cut);
    assert_eq!(cut([LaneCut::End; 2]), None);
    assert_eq!(lists.get(left.lanes.unwrap()), [at(2), at(4)]);
}

/// The places grow with every cut of a flow, through the containers in it and with the floats that are placed.
#[test]
fn the_places_in_a_flow_are_in_the_order_of_its_cuts() {
    let mut inner = GalleyFlow::new();
    inner.content(10.0).float(5.0, FloatSide::Top).paragraph(&[10.0; 3], 1, 1, false).float(5.0, FloatSide::Top);
    let mut flow = GalleyFlow::new();
    flow.paragraph(&[10.0; 2], 1, 1, false).container(inner, 2, ColumnFill::Auto, (0.0, 0.0)).row(vec![lane(&[10.0; 2])], (0.0, 0.0)).content(10.0);
    let (problem, service) = flow.finish(page(100.0));
    let nodes: Vec<BoxRef> = problem.items.iter().filter_map(|item| match *item {
        Item::Container { node, .. } => Some(node),
        _ => None,
    }).collect();
    let inside = |node: BoxRef| service.places(node);
    let places = Places::new(&problem.items, |_| 3, inside);
    let at = |item: usize| ContainerCut::at_item(item);
    let within = |item: usize, cut| ContainerCut { cut: Some(Cut(cut)), ..at(item) };
    // the paragraph, the container (1) with its four items and its end, the row (7) with its lane and its end, and the box
    let row_cut = |item| {
        let places = Places::new(&lane(&[10.0; 2]).finish(page(100.0)).0.items, |_| 0, |_| unreachable!());
        CutLists::default().cut(&[item], [&places]).unwrap().cut.unwrap().0
    };
    let cuts = [
        at(0), within(0, 0), within(0, 3), at(1), at(2),
        // the first float waits, also behind the paragraph and with the second one, and then none does
        at(4).with_waiting(Some(3)), within(4, 1).with_waiting(Some(3)), at(6).with_waiting(Some(3)), at(6).with_waiting(Some(5)),
        at(7), at(8), within(8, row_cut(LaneCut::Start)), within(8, row_cut(LaneCut::At(at(0)))), within(8, row_cut(LaneCut::At(at(2)))), at(10),
    ];
    let numbers: Vec<u32> = cuts.iter().map(|&cut| places.in_front_of(cut)).collect();
    assert!(numbers.windows(2).all(|pair| pair[0] < pair[1]), "{numbers:?}");
    assert_eq!(nodes.len(), 2);
}

/// A lane alone is split like a container with one column.
#[test]
fn a_row_with_one_lane_is_split_as_a_container_with_one_column() {
    let mut rng = Rng(0x0bad_cafe_1234_5678);
    let mut split = 0;
    for number in 0..200 {
        let inner = random_nested(&mut rng, 1, Some(1).filter(|_| number % 2 == 0), &mut (0, 0));
        let (mut row, mut columns) = (lane(&[30.0]), lane(&[30.0]));
        let edges = (5.0 * rng.next(3) as f64, 5.0 * rng.next(3) as f64);
        row.break_(ALLOWED).row(vec![inner.clone()], edges).break_(ALLOWED).content(20.0);
        columns.break_(ALLOWED).container(inner, 1, ColumnFill::Auto, edges).break_(ALLOWED).content(20.0);
        let ((_, row), (_, columns)) = (solve(row, 100.0), solve(columns, 100.0));
        assert_eq!(used(&row), used(&columns), "{number}");
        split += u32::from(row.len() > 2);
    }
    assert!(split > 80, "{split}");
}

/// A row takes as many pages as the lane does that takes the most of them on its own: the lanes do not
/// keep each other from filling the pages.
#[test]
fn a_row_takes_as_many_pages_as_its_longest_lane() {
    let mut rng = Rng(0x51ed_270b_9f3c_2a11);
    let mut seen = [0; 8];
    for number in 0..300 {
        let lanes: Vec<GalleyFlow> = (0..1 + rng.next(4)).map(|_| in_one_column(&mut rng, 1, &mut GalleyFlow::new())).collect();
        let alone = lanes.iter().map(|lane| solve(lane.clone(), 100.0).1.len()).max().unwrap();
        let (_, fills) = solve(row(lanes), 100.0);
        assert_eq!(fills.len(), alone, "{number}");
        seen[alone.min(7)] += 1;
    }
    assert!(seen[2..].iter().all(|&count| count > 5), "{seen:?}");
}

/// A random flow with rows and containers with columns in it, in each other.
fn random_rows(rng: &mut Rng, depth: usize, floats: Option<usize>, counts: &mut (usize, usize)) -> GalleyFlow {
    let mut flow = GalleyFlow::new();
    let count = 1 + rng.next(4);
    for number in 0..count {
        let edges = (5.0 * rng.next(2) as f64, 5.0 * rng.next(2) as f64);
        if depth == 0 || rng.next(3) == 0 {
            flow.content(10.0 * (1 + rng.next(3)) as f64);
            counts.0 += 1;
            let lines = 1 + rng.next(6) as usize;
            flow.break_at(ALLOWED, BreakLevel::Column).paragraph(&vec![10.0; lines], 1 + rng.next(2) as u32, 1 + rng.next(2) as u32, false);
            counts.1 += lines;
        } else if rng.next(3) == 0 {
            let inner = random_rows(rng, depth - 1, floats, counts);
            flow.container(inner, 1 + rng.next(3) as usize, ColumnFill::Balance, edges);
        } else {
            let lanes = (0..1 + rng.next(3)).map(|_| random_rows(rng, depth - 1, floats, counts)).collect();
            flow.row(lanes, edges);
        }
        if floats == Some(depth) && rng.next(2) == 0 {
            flow.float(10.0 * (1 + rng.next(3)) as f64, [FloatSide::Top, FloatSide::Bottom][rng.next(2) as usize]);
        }
        if number + 1 < count {
            let level = [BreakLevel::Column, BreakLevel::Page][rng.next(2) as usize];
            match rng.next(9) {
                0 => flow.break_at(BreakKind::Forced, level),
                1 => flow.break_at(BreakKind::Avoid, level),
                _ => flow.break_at(ALLOWED, level),
            };
        }
    }
    flow
}

/// Whatever is in whatever: all of the content is there once, in its order, and nothing is higher than what it is in.
#[test]
fn rows_and_columns_in_each_other_have_all_of_their_content_once() {
    let mut rng = Rng(0x7f4a_7c15_9e37_79b9);
    let (mut split, mut floats, mut waits) = (0, 0, 0);
    for number in 0..150 {
        let (mut counts, mut flow) = ((0, 0), GalleyFlow::new());
        for _ in 0..2 {
            let lanes = (0..1 + rng.next(3)).map(|_| random_rows(&mut rng, 2, [None, Some(0), Some(1)][number % 3], &mut counts)).collect();
            flow.row(lanes, (0.0, 0.0)).break_(ALLOWED);
        }
        flow.content(10.0);
        counts.0 += 1;
        flow.earlier([&[][..], &[20.0, 10.0][..]][number % 2]);
        let expected = flow.floats();
        let (fills, placed) = placed(flow, 120.0, number % 4 > 1);
        assert_eq!((placed.boxes.len(), placed.lines.len(), placed.floats.len()), (counts.0, counts.1, expected), "{number}");
        let boxes: std::collections::HashSet<u32> = placed.boxes.iter().map(|(node, _)| node.0).collect();
        let lines: std::collections::HashSet<(u32, u32)> = placed.lines.iter().map(|&(par, line, _)| (par.0, line)).collect();
        assert_eq!((boxes.len(), lines.len()), counts, "{number}");
        for pair in placed.lines.windows(2) {
            assert!(pair[0].0 != pair[1].0 || (pair[0].1 < pair[1].1 && pair[0].2 <= pair[1].2), "{number}");
        }
        for (fill, page) in fills.iter().zip(1..) {
            assert!(fill.overflow || fill.used <= 120.0, "{number}: page {page} has {}", fill.used);
        }
        split += u32::from(fills.len() > 2);
        floats += expected;
        waits += u32::from(fills.iter().any(|fill| fill.orphan_violation));
    }
    assert!(split > 100 && floats > 100, "{split} {floats} {waits}");
}

/// A flow with rows, and what is around them, on pages of `block_size`.
fn random_flow_with_rows(rng: &mut Rng, earlier: &[f64]) -> (Problem, GalleyService) {
    let mut flow = GalleyFlow::new();
    for _ in 0..1 + rng.next(3) {
        for _ in 0..rng.next(4) {
            flow.content(10.0 * (1 + rng.next(4)) as f64).break_([ALLOWED, ALLOWED, BreakKind::Avoid][rng.next(3) as usize]);
        }
        let lanes = (0..1 + rng.next(4)).map(|_| random_rows(rng, 1, Some(0), &mut (0, 0))).collect();
        flow.row(lanes, (0.0, 0.0)).break_(ALLOWED);
    }
    flow.content(10.0).earlier(earlier);
    flow.finish(page(100.0 + 10.0 * rng.next(4) as f32))
}

/// The exact solver takes the places in the order of their ranks, so that is only right if every page leads to a
/// place of a higher rank. Then it finds what a search finds that looks at every page again until
/// nothing gets cheaper, in no order.
#[test]
fn pages_lead_to_higher_ranks_and_the_cheapest_ones_are_found() {
    let mut rng = Rng(0x2468_ace0_1357_9bdf);
    let (mut edges_seen, mut same, mut several) = (0, 0, 0);
    for number in 0..200 {
        let earlier = [&[][..], &[10.0][..], &[30.0, 20.0, 10.0][..]][number % 3];
        let (problem, mut service) = random_flow_with_rows(&mut rng, earlier);
        let mut kernel = Kernel::new(&problem, &mut service);
        let objective = CssObjective::default();
        let (_, best, _) = solve_whole(&mut kernel, &objective);

        // all places, and the pages between them
        let mut graph = PageGraph::new(&mut kernel);
        let start = graph.start();
        let mut places = vec![start];
        let mut numbers = HashMap::from([(graph.key(&start), 0usize)]);
        let mut edges: Vec<(usize, usize, PageEdge)> = vec![];
        let mut next = 0;
        while next < places.len() {
            let mut found = vec![];
            if !graph.is_end(&places[next]) {
                graph.edges(&places[next], &mut found);
            }
            let from = graph.key(&places[next]);
            for (edge, place) in found {
                let key = graph.key(&place);
                assert!(graph.rank(from) < graph.rank(key), "{number}: {from:?} {key:?}");
                // (the rank ends with the number of the token, which grows most of the time, whatever the places are)
                let (before, after) = (graph.kernel.position(from.0), graph.kernel.position(key.0));
                assert!(before == after || before.order() < after.order(), "{number}: {before:?} {after:?}");
                let to = *numbers.entry(key).or_insert_with(|| {
                    places.push(place);
                    places.len() - 1
                });
                edges.push((next, to, edge));
            }
            next += 1;
        }
        let ends: Vec<bool> = places.iter().map(|place| graph.is_end(place)).collect();
        let mut costs: Vec<Option<CssCost>> = vec![None; places.len()];
        costs[0] = Some(objective.zero());
        // (the edges in the wrong order, to not depend on it)
        loop {
            let mut changed = false;
            for (from, to, edge) in edges.iter().rev() {
                let (Some(so_far), Some(page)) = (costs[*from], objective.page_cost(&edge.fill, edge.last)) else { continue };
                let cost = objective.combine(&so_far, &page, edge.index);
                if costs[*to].is_none_or(|known| cost < known) {
                    (costs[*to], changed) = (Some(cost), true);
                }
            }
            if !changed {
                break;
            }
        }
        let cheapest = costs.iter().zip(&ends).filter(|&(_, &end)| end).filter_map(|(cost, _)| *cost).min_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(cheapest, Some(best), "{number}");

        // (the test is about places that are not in an order: rows that went on at the same number of places)
        let row_cuts: Vec<ContainerCut> = numbers
            .keys()
            .filter_map(|key| match graph.kernel.position(key.0) {
                Position::InContainer { cut, .. } => Some(cut),
                _ => None,
            })
            .collect();
        let numbers: std::collections::HashSet<_> = row_cuts.iter().map(|cut| cut.cut).collect();
        same += u32::from(numbers.len() < row_cuts.len());
        several += u32::from(row_cuts.len() > 5);
        edges_seen += edges.len();
    }
    assert!(edges_seen > 3000 && same > 10 && several > 50, "{edges_seen} {same} {several}");
}

/// A row with many lanes can go on in a few times as many places as one with a single lane, and not in the
/// product of what its lanes have, if only the page that it starts on can end earlier.
#[test]
fn a_row_with_many_lanes_goes_on_in_few_places() {
    let mut rng = Rng(0x1122_3344_5566_7788);
    let mut most = [0; 3];
    for (number, lanes) in [1, 3, 8].into_iter().enumerate() {
        for _ in 0..5 {
            let mut flow = GalleyFlow::new();
            for _ in 0..12 {
                flow.content(10.0).break_(ALLOWED);
            }
            let lanes = (0..lanes)
                .map(|_| {
                    let (mut lane, line) = (GalleyFlow::new(), 13.0 + rng.next(6) as f64);
                    for _ in 0..70 {
                        lane.paragraph(&vec![line; 1 + rng.next(9) as usize], 2, 2, false).gap(7.0).break_(ALLOWED);
                    }
                    lane.content(1.0);
                    lane
                })
                .collect();
            flow.row(lanes, (0.0, 0.0)).earlier(&[45.0, 30.0, 15.0]);
            let (problem, mut service) = flow.finish(page(640.0));
            let mut kernel = Kernel::new(&problem, &mut service);
            let (solution, _, found) = solve_whole(&mut kernel, &CssObjective::default());
            assert!(solution.pages.len() >= 6);
            most[number] = most[number].max(found / solution.pages.len());
        }
    }
    // (there are more, as the lanes tell the places apart that the row can start at. If every page could end earlier,
    // there would be more on every page than on the one in front)
    assert!(most[2] <= 4 * most[0], "{most:?}");
}
