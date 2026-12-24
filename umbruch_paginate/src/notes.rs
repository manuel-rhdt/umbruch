//! The search for the pages of a flow that calls for footnotes.
//!
//! A note that has not started may wait for any number of pages, so the places where a page can start
//! are a place in the flow and any list of notes in front of it that wait: their number grows with
//! the square of the length of the document, and almost none of them is on a way that is any good.
//! The search here leaves out what cannot be on a cheapest way, and finds the way that a search in the
//! whole graph finds.
//!
//! - **What the rest costs at least.** Notes take room from a page and add to its cost, so the pages
//!   behind a place cost at least what they cost without notes ([`Bounds`]). There is one such number
//!   for every place in the flow, whatever waits there.
//! - **What the whole costs at most.** That is the cost of any pagination. Some are found by searches
//!   that leave out most of the graph ([`SEARCHES`]).
//!
//! A place is left out if the cost of the way to it and what the rest costs at least are more than
//! what the whole costs at most. All ways that cost the least are kept, so the choice among them is
//! the same, too.

use crate::flow::PageKind;
use crate::graph::{shortest_path_in, shortest_path_through, Graph, PageEdge, PageGraph, PageRank};
use crate::kernel::{FloatList, Kernel, PageStart};
use crate::solver::{Objective, PageSearch};
use crate::token::BreakToken;
use rustc_hash::FxHashMap as HashMap;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// What a search leaves out besides what costs too much.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum LeavesOut {
    /// The places where more notes wait that have not started than the number.
    Waiting(usize),
    /// The ways to a place that cost more than another one with other notes that wait
    /// ([`Bounds::is_cheapest`]).
    Dearer,
    Nothing,
}

/// The searches, until one is known to have found the best pagination. The last one always has: it
/// gets to no more places than a search of the whole graph. The ones before it only find what the
/// whole costs at most, so they decide how long it takes and not which pages are found. No note has
/// to wait in most documents, and few in most others, where the first ones are enough. If the text
/// calls for more notes than there is room for, a small number finds nothing, and the cheapest way to
/// every place is not much worse than the best pagination.
const SEARCHES: [LeavesOut; 6] = [
    LeavesOut::Waiting(0),
    LeavesOut::Waiting(2),
    LeavesOut::Waiting(8),
    LeavesOut::Dearer,
    LeavesOut::Waiting(32),
    LeavesOut::Nothing,
];

/// What the pages behind every place cost at least, for the places that were asked for. The numbers
/// are found by a search without notes that starts at a place when it is first asked for.
pub(crate) struct Bounds<C> {
    index: HashMap<(BreakToken, FloatList), u32>,
    places: Vec<Place<C>>,
    /// The places that were found and not walked yet.
    queue: BinaryHeap<Reverse<(PageRank, u32)>>,
    /// The places of one search in the order that they were walked in, with the end of their links.
    walked: Vec<(u32, usize)>,
    /// The pages that leave the places of `walked`, one place after the other: where they lead to and
    /// what they cost.
    links: Vec<(u32, C)>,
    edges: Vec<(PageEdge, PageStart)>,
    /// By the number of a list of what waits: the floats in it, and the number of the notes that have
    /// not started.
    waiting: Vec<Option<(FloatList, usize)>>,
}

struct Place<C> {
    start: PageStart,
    /// What the pages from here on cost at least, once it is known.
    least: Option<C>,
    /// The cost of the cheapest way to here so far ([`Bounds::is_cheapest`]).
    way: Option<C>,
}

impl<C> Default for Bounds<C> {
    fn default() -> Self {
        Bounds {
            index: HashMap::default(),
            places: Vec::new(),
            queue: BinaryHeap::new(),
            walked: Vec::new(),
            links: Vec::new(),
            edges: Vec::new(),
            waiting: Vec::new(),
        }
    }
}

impl<C: Clone + PartialOrd> Bounds<C> {
    fn clear(&mut self) {
        self.index.clear();
        self.places.clear();
        self.waiting.clear();
    }

    /// Whether a way that costs `cost` is the cheapest one to the place `slot` so far, whatever waits
    /// there.
    fn is_cheapest(&mut self, slot: u32, cost: &C) -> bool {
        let way = &mut self.places[slot as usize].way;
        let is_cheapest = way.as_ref().is_none_or(|way| cost < way);
        if is_cheapest {
            *way = Some(cost.clone());
        }
        is_cheapest
    }

    /// The floats that wait, and the number of the notes that wait and have not started.
    fn waiting(&mut self, kernel: &mut Kernel<'_>, list: FloatList) -> (FloatList, usize) {
        let number = list.0 as usize;
        if self.waiting.len() <= number {
            self.waiting.resize(number + 1, None);
        }
        *self.waiting[number].get_or_insert_with(|| kernel.split_waiting(list))
    }

    /// What the pages from `start` on cost at least, whatever notes wait there, and the number of the
    /// place. `floats` are the floats that wait.
    fn least<O: Objective<Cost = C>>(&mut self, kernel: &mut Kernel<'_>, objective: &O, start: &PageStart, floats: FloatList) -> (u32, C) {
        let slot = match self.index.get(&(start.at, floats)) {
            Some(&slot) => slot,
            None => {
                let slot = self.find(kernel, PageStart { carry: floats, ..*start });
                self.search(kernel, objective);
                slot
            }
        };
        (slot, self.places[slot as usize].least.clone().unwrap_or_else(|| objective.zero()))
    }

    /// The number of a place, which is queued if it is new.
    fn find(&mut self, kernel: &mut Kernel<'_>, start: PageStart) -> u32 {
        if let Some(&slot) = self.index.get(&(start.at, start.carry)) {
            return slot;
        }
        let slot = self.places.len() as u32;
        self.index.insert((start.at, start.carry), slot);
        self.places.push(Place { start, least: None, way: None });
        let mut graph = PageGraph::new(kernel);
        let key = graph.key(&start);
        self.queue.push(Reverse((graph.rank(key), slot)));
        slot
    }

    /// Finds what the places that are queued and the ones behind them cost at least.
    fn search<O: Objective<Cost = C>>(&mut self, kernel: &mut Kernel<'_>, objective: &O) {
        self.walked.clear();
        self.links.clear();
        while let Some(Reverse((_, slot))) = self.queue.pop() {
            let start = self.places[slot as usize].start;
            if kernel.is_final(&start) {
                self.places[slot as usize].least = Some(objective.zero());
                continue;
            }
            // Pages of notes alone change whether the pages behind them are left or right pages, so a
            // place is both.
            let both = kernel.left_right_matter() && kernel.kind(start.index) != PageKind::First;
            let mut complete = true;
            for index in start.index..=start.index + usize::from(both) {
                complete &= kernel.candidates_without_notes(&PageStart { index, ..start });
                let mut edges = std::mem::take(&mut self.edges);
                edges.clear();
                PageGraph::new(kernel).listed_edges(&PageStart { index, ..start }, &mut edges);
                for (edge, next) in edges.drain(..) {
                    let next = self.find(kernel, next);
                    if let Some(cost) = objective.page_cost(&edge.fill, edge.last).and_then(|cost| objective.without_notes(&cost)) {
                        self.links.push((next, cost));
                    }
                }
                self.edges = edges;
            }
            // (nothing is known about the pages behind a place where the walk does not list all)
            if !complete {
                self.places[slot as usize].least = Some(objective.zero());
            }
            self.walked.push((slot, self.links.len()));
        }
        // the places at the end of the flow first: every page leads to a later place
        for number in (0..self.walked.len()).rev() {
            let (slot, end) = self.walked[number];
            if self.places[slot as usize].least.is_some() {
                continue;
            }
            let first = number.checked_sub(1).map_or(0, |before| self.walked[before].1);
            let mut least: Option<C> = None;
            for (next, page) in &self.links[first..end] {
                let cost = match &self.places[*next as usize].least {
                    Some(rest) => objective.combine(rest, page, 0),
                    None => page.clone(),
                };
                if least.as_ref().is_none_or(|least| cost < *least) {
                    least = Some(cost);
                }
            }
            self.places[slot as usize].least = least;
        }
    }
}

/// The cheapest pages for the objective, as [`shortest_path_in`] finds them in the graph of the pages
/// of the kernel, into `search`. The objective must know the cost of a page without its notes
/// ([`Objective::without_notes`]).
pub(crate) fn cheapest_pages<O: Objective>(
    kernel: &mut Kernel<'_>,
    objective: &O,
    search: &mut PageSearch<O::Cost>,
    bounds: &mut Bounds<O::Cost>,
) -> bool {
    cheapest_pages_by(&SEARCHES, kernel, objective, search, bounds)
}

/// [`cheapest_pages`] by other searches, of which the last one leaves out nothing.
pub(crate) fn cheapest_pages_by<O: Objective>(
    searches: &[LeavesOut],
    kernel: &mut Kernel<'_>,
    objective: &O,
    search: &mut PageSearch<O::Cost>,
    bounds: &mut Bounds<O::Cost>,
) -> bool {
    bounds.clear();
    let mut graph = PageGraph::new(kernel);
    let weigh = &mut |edge: &PageEdge| objective.page_cost(&edge.fill, edge.last);
    let combine = &mut |so_far: &O::Cost, page: &O::Cost, edge: &PageEdge| objective.combine(so_far, page, edge.index);
    // what the whole costs at most
    let mut most: Option<O::Cost> = None;
    for &leaves_out in searches {
        let limit = if let LeavesOut::Waiting(limit) = leaves_out { limit } else { usize::MAX };
        // what the whole costs at least with more notes that wait than the limit
        let mut others: Option<O::Cost> = None;
        let found = shortest_path_through(&mut graph, search, objective.zero(), weigh, combine, &mut |graph, node, before, cost| {
            let (floats, unstarted) = bounds.waiting(graph.kernel, node.carry);
            let allowed = unstarted <= limit;
            if allowed && most.is_none() && leaves_out != LeavesOut::Dearer {
                return true;
            }
            let (slot, least) = bounds.least(graph.kernel, objective, node, floats);
            let whole = objective.combine(cost, &least, node.index);
            if most.as_ref().is_some_and(|most| whole > *most) {
                return false;
            }
            if !allowed && others.as_ref().is_none_or(|others| whole < *others) {
                others = Some(whole);
            }
            // (a page of notes alone leads from a place to the same place, where it costs more than
            // what it goes on from: a way that needs one would have no end)
            allowed && (leaves_out != LeavesOut::Dearer || node.at == before.at || bounds.is_cheapest(slot, cost))
        });
        let cost = search.cost().filter(|_| found);
        // (what is left out costs more, not the same: ways that cost the same are compared)
        let done = leaves_out != LeavesOut::Dearer && others.is_none_or(|others| cost.is_some_and(|cost| others > *cost));
        if done && (found || most.is_none()) {
            return found;
        }
        if let Some(cost) = cost {
            if most.as_ref().is_none_or(|most| cost < most) {
                most = Some(cost.clone());
            }
        }
    }
    debug_assert!(false, "the bounds left out a pagination that they were made from");
    shortest_path_in(&mut graph, search, objective.zero(), weigh, combine)
}
