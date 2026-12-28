//! Rows: containers whose contents are beside each other, such as the cells of a table row, the
//! items of a grid row or the ones of a flex line.
//!
//! The contents are parallel fragmentation flows
//! (https://www.w3.org/TR/css-break-3/#parallel-flows): each of them, a *lane*, is broken on its own,
//! and goes on on the next page where it was cut. A lane is a container with one column, which the
//! layout service knows the fragments of, so what is in it can be split like anything else. The
//! fragment of a row for a room is made of the fragments that its lanes have for that room
//! ([`fill_row`]).
//!
//! Where a row goes on is a cut for every lane. A [`ContainerCut`] has the number of the list of these cuts
//! ([`CutLists`]). Such lists have no order that all of them are in, as one lane can be further and another less
//! far. The search for the pages only needs a number that grows from every page to the next, which is
//! how many places to break at the lanes have passed, added up ([`Places`]).

use crate::flow::{BoxRef, BreakKind, BreakLevel, Item, ParId};
use crate::service::{FootnoteCost, Fragment, Room};
use crate::store::Numbered;
use crate::token::{ContainerCut, Cut, CutList};
use std::num::NonZeroU32;

/// How much higher than its room a lane can be, for sizes that are rounded.
const ROUNDING: f64 = 1.0e-3;

/// How far a lane of a row has come.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum LaneCut {
    /// Nothing of the lane is on a page yet.
    Start,
    /// The lane goes on here.
    At(ContainerCut),
    /// All of the lane is on the pages in front.
    End,
}

impl LaneCut {
    /// Where the next fragment of the lane starts (`None`: at the start of the lane), as the layout service is
    /// asked for it. Not for a lane that has ended.
    pub fn goes_on_at(self) -> Option<ContainerCut> {
        match self {
            LaneCut::Start => None,
            LaneCut::At(cut) => Some(cut),
            LaneCut::End => panic!("there is nothing left of the lane"),
        }
    }
}

/// The lists of the cuts of rows: equal lists have one number. The layout service keeps them for as
/// long as it is asked about the document.
#[derive(Debug, Clone)]
pub struct CutLists(Numbered<LaneCut>);

impl Default for CutLists {
    fn default() -> Self {
        let mut lists = Numbered::default();
        // (the empty list gets the number 0)
        lists.clear();
        CutLists(lists)
    }
}

impl CutLists {
    /// How far the lanes have come where the row goes on.
    pub fn get(&self, list: CutList) -> &[LaneCut] {
        self.0.get(list.0.get())
    }

    /// The cut of a row whose lanes have come this far, or `None` if all of them have ended. `places` are the ones
    /// of the lanes.
    pub fn cut<'p>(&mut self, lanes: &[LaneCut], places: impl IntoIterator<Item = &'p Places>) -> Option<ContainerCut> {
        if lanes.iter().all(|&lane| lane == LaneCut::End) {
            return None;
        }
        Some(self.cut_behind(lanes, lanes.iter().zip(places).map(|(&lane, places)| places.passed(lane)).sum()))
    }

    /// The cut of a container that goes on where `list` says, for a layout service that has more to say than how far each
    /// lane has come. `passed` has to grow from every fragment of the container to the next ([`Places::passed`]).
    pub fn cut_behind(&mut self, list: &[LaneCut], passed: u32) -> ContainerCut {
        let list = NonZeroU32::new(self.0.number(list)).expect("the list is not empty");
        ContainerCut { item: 0, cut: Some(Cut(passed)), lanes: Some(CutList(list)), ..ContainerCut::at_item(0) }
    }
}

/// How many places to break at a flow has in front of any cut in it. The numbers grow from cut to cut
/// in the order of the flow, and are only compared: between two cuts there can be numbers that no cut has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// For every number that an item has in a cut ([`Numbering`](crate::Numbering)): the places in front of the
    /// item, and the floats. The last entry is the end of the flow.
    in_front: Vec<(u32, u32)>,
}

impl Places {
    /// The places in the flow of `items`. `last_cut` is the greatest cut that a paragraph can have, and
    /// `inside` has the places in a container.
    pub fn new<'p>(items: &[Item], mut last_cut: impl FnMut(ParId) -> u32, mut inside: impl FnMut(BoxRef) -> &'p Places) -> Self {
        let mut in_front = Vec::with_capacity(items.len() + 1);
        let (mut places, mut floats) = (0, 0);
        for item in items {
            in_front.push((places, floats));
            places += 1;
            match *item {
                // (in front of the paragraph, and at the cuts from 0 on)
                Item::Paragraph { id, .. } => places += last_cut(id) + 1,
                Item::Float { .. } => floats += 1,
                Item::Container { node, .. } => {
                    let inner = inside(node);
                    // (with its end, which has a number, too)
                    in_front.extend(inner.in_front.iter().map(|&(place, float)| (places + place, floats + float)));
                    let last = inner.in_front.last().expect("the end is always there");
                    (places, floats) = (places + last.0, floats + last.1);
                }
                _ => {}
            }
        }
        in_front.push((places, floats));
        Places { in_front }
    }

    /// The places in a container that has no items, but can be cut at offsets up to `last`
    /// ([`ContainerCut::at_offset`]).
    pub fn of_offsets(last: u32) -> Self {
        Places { in_front: vec![(0, 0), (last + 2, 0)] }
    }

    /// The places in a row with these lanes.
    pub fn of_row<'p>(lanes: impl IntoIterator<Item = &'p Places>) -> Self {
        Self::of_offsets(lanes.into_iter().map(|lane| lane.passed(LaneCut::End)).sum())
    }

    /// The places in front of a cut. A float is passed when it is placed, not where it is called for: a fragment
    /// can have nothing but floats that waited.
    pub fn in_front_of(&self, cut: ContainerCut) -> u32 {
        let (places, floats) = self.in_front[cut.item as usize];
        let floats = cut.waiting.map_or(floats, |waiting| self.in_front[waiting as usize].1);
        places + floats + cut.cut.map_or(0, |cut| cut.0 + 1)
    }

    /// The places that a lane with this content has passed.
    pub fn passed(&self, lane: LaneCut) -> u32 {
        match lane {
            LaneCut::Start => 0,
            // (its top edge is on the pages in front, also if it goes on in front of its first item)
            LaneCut::At(cut) => 1 + self.in_front_of(cut),
            LaneCut::End => {
                let &(places, floats) = self.in_front.last().expect("the end is always there");
                2 + places + floats
            }
        }
    }
}

/// The fragment of a row for a room, which [`fill_row`] finds. A caller keeps one, so that its room is kept.
#[derive(Debug, Clone, Default)]
pub struct RowFill {
    /// What every lane has for the room: `None` for one that has ended.
    lanes: Vec<Option<Fragment>>,
    /// How far the lanes are behind the fragment.
    ends: Vec<LaneCut>,
    /// The fragment, without where it ends.
    row: Option<Fragment>,
}

impl RowFill {
    /// The fragment, as the layout service answers ([`LayoutService::fragment`](crate::LayoutService::fragment)).
    /// Where it ends gets a number in `lists`. `places` are the ones of the lanes.
    pub fn fragment<'p>(&self, lists: &mut CutLists, places: impl IntoIterator<Item = &'p Places>) -> Fragment {
        Fragment { end: lists.cut(&self.ends, places), ..self.filled() }
    }

    /// The fragment without where it ends (`end` is `None`), for a layout service that has more to say about that than how
    /// far the lanes have come ([`CutLists::cut_behind`]).
    pub fn filled(&self) -> Fragment {
        self.row.expect("the row was filled")
    }

    /// How far the lanes are behind the fragment.
    pub fn ends(&self) -> &[LaneCut] {
        &self.ends
    }
}

/// Finds the fragment that a row has in the `room` from where its lanes have come (`from`) on. `fill` is asked for the
/// fragment of a lane, by its number and where it goes on: the one that fills the room, or the least that can be
/// placed if nothing fits.
///
/// Every lane fills the room on its own. A forced break in one is no break for the others, which
/// go on to the end of the page.
///
/// If the next thing in a lane has no room, but would have on a page that has nothing else, the lane waits for that
/// page. This is counted as a break that should be avoided, so that the row starts on the next page if it can. If
/// nothing fits in any lane, no lane waits: a fragment has something of the row.
pub fn fill_row(from: &[LaneCut], room: Room, mut fill: impl FnMut(usize, Option<ContainerCut>) -> Fragment, found: &mut RowFill) {
    let RowFill { lanes, ends, row: filled } = found;
    lanes.clear();
    ends.clear();
    lanes.extend(from.iter().enumerate().map(|(lane, &from)| (from != LaneCut::End).then(|| fill(lane, from.goes_on_at()))));
    let fits = |lane: &Fragment, height: f64| lane.used <= height + ROUNDING;
    let some_fit = lanes.iter().flatten().any(|lane| fits(lane, room.available));

    let mut row = Fragment {
        end: None,
        used: 0.0,
        end_kind: BreakKind::Allowed,
        end_level: BreakLevel::Column,
        floats_left: true,
        orphan_violation: false,
        widow_violation: false,
        avoid_violation: false,
        footnotes: FootnoteCost::default(),
    };
    let (mut avoided, mut ended) = (false, true);
    for (&from, lane) in from.iter().zip(&*lanes) {
        let Some(lane) = lane else {
            ends.push(LaneCut::End);
            continue;
        };
        let waits = some_fit && !room.last && !fits(lane, room.available) && fits(lane, room.fresh);
        if waits {
            ends.push(from);
            (row.avoid_violation, row.floats_left, ended) = (true, false, false);
            continue;
        }
        ends.push(lane.end.map_or(LaneCut::End, LaneCut::At));
        row.used = row.used.max(lane.used);
        row.orphan_violation |= lane.orphan_violation;
        row.widow_violation |= lane.widow_violation;
        row.avoid_violation |= lane.avoid_violation;
        row.footnotes = row.footnotes.plus(lane.footnotes);
        if lane.end.is_none() {
            continue;
        }
        ended = false;
        row.floats_left &= lane.floats_left;
        avoided |= lane.end_kind == BreakKind::Avoid;
        if lane.end_kind.is_forced() {
            // (the other lanes go on on the page that the lane goes on on: a left or a right one, if one of the lanes
            // asks for that)
            if matches!(row.end_kind, BreakKind::Allowed | BreakKind::Forced) {
                row.end_kind = lane.end_kind;
            }
            if lane.end_level == BreakLevel::Page {
                row.end_level = BreakLevel::Page;
            }
        }
    }
    row.floats_left &= !ended;
    match row.end_kind {
        BreakKind::Allowed if avoided => row.end_kind = BreakKind::Avoid,
        _ => row.avoid_violation |= avoided,
    }
    *filled = Some(row);
}
