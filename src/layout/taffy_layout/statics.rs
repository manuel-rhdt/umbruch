//! Where the out-of-flow boxes are that have no `top` and no `bottom`, if they are in a box that is split.
//!
//! Such a box is where it would be if it were in the flow (its static position). It is written with its containing block, which
//! can be far outside, and Taffy lays that out with all of a flex container, of a table or of a box with a height in it, though
//! a page has a part of them only. So what is written of a box that is split says which of the static positions in it are on the
//! page, and where.

use super::Writer;
use super::tree::{UmbruchTree, node_id, node_is_out_of_flow};
use rustc_hash::FxHashMap as HashMap;
use taffy::tree::{AxisStaticEdge, LayoutOutput, NodeId};

/// What a page has of the static positions.
#[derive(Default)]
pub(super) struct StaticPlaces {
    /// Whether there are such boxes in the document. (Nothing is kept if there are none.)
    any: bool,
    /// The tops of the static positions that are in the parts of the boxes that are split.
    found: HashMap<NodeId, f32>,
    /// The boxes that the page has a part of, and whether that has the static positions which are in the box itself and in no
    /// item of it: the first part of a grid or a flex container does.
    cut: HashMap<NodeId, bool>,
    /// The boxes in them that are on the page as a whole, and their tops.
    whole: HashMap<NodeId, f32>,
}

impl StaticPlaces {
    pub fn new(any: bool) -> Self {
        StaticPlaces { any, ..Default::default() }
    }

    pub fn add_cut(&mut self, id: NodeId, has_own: bool) {
        if self.any {
            self.cut.insert(id, has_own);
        }
    }

    pub fn add_whole(&mut self, id: NodeId, top: f32) {
        if self.any {
            self.whole.insert(id, top);
        }
    }
}

impl UmbruchTree<'_, '_> {
    /// Whether a box that is out of the flow is at its static position on the block axis of a horizontal flow.
    pub(super) fn is_at_static_place(&self, id: NodeId) -> bool {
        let inset = &self.node(id).style.inset;
        inset.top.is_auto() && inset.bottom.is_auto() && node_is_out_of_flow(self, id)
    }

    /// The boxes that the layout of a part of a box has not placed, because their containing block is around it, and the tops
    /// that they have in it.
    pub(super) fn unplaced(&self, output: &LayoutOutput) -> Vec<(NodeId, f32)> {
        let candidates = output.oof_candidates.as_slice().iter().filter(|candidate| self.is_at_static_place(candidate.node));
        candidates
            .map(|candidate| {
                let (layout, place) = (&self.node(candidate.node).layout, &candidate.static_position.y);
                let free = place.area.end - place.area.start - layout.size.height - layout.margin.vertical_axis_sum();
                let moved = match place.align.keyword {
                    _ if place.area.end <= place.area.start => 0.0,
                    AxisStaticEdge::Start => 0.0,
                    AxisStaticEdge::Center => free / 2.0,
                    AxisStaticEdge::End => free,
                };
                (candidate.node, place.area.start + moved + layout.margin.top)
            })
            .collect()
    }
}

impl Writer<'_, '_> {
    fn box_around(&self, id: NodeId) -> Option<NodeId> {
        let slot = self.nodes.slot(id);
        // (the row groups of a table are no kids of it, and the boxes in lines are in no flow)
        self.box_parents[slot].map(node_id).or(self.flow_parents[slot])
    }

    /// Whether an out-of-flow box is a kid of the box `id`.
    pub(super) fn is_kid_of(&self, child: NodeId, id: NodeId) -> bool {
        self.box_around(child) == Some(id)
    }

    /// The top of an out-of-flow box at its static position on the page, which is `y` below the top of the box `id` in the layout
    /// of that. `None` if it is not on the page.
    pub(super) fn static_top(&self, child: NodeId, id: NodeId, top: f32, y: f32) -> Option<f32> {
        let natural = Some(top + y);
        let inset = &self.node(child).style.inset;
        if !self.statics.any || self.node(id).flow.is_vertical() || !(inset.top.is_auto() && inset.bottom.is_auto()) {
            return natural;
        }
        if let Some(&found) = self.statics.found.get(&child) {
            return Some(found);
        }
        // the box around it that is on the page as a whole, and how far below the box `id` it is in the layout of that
        let mut whole = None;
        let mut offset = 0.0;
        let mut around = self.box_around(child);
        while let Some(current) = around.filter(|&around| around != id) {
            if whole.is_none() {
                whole = self.statics.whole.get(&current).copied();
                let is_elsewhere = || self.node(current).span.as_ref().is_some_and(|span| !self.within.window.has(span));
                match self.statics.cut.get(&current) {
                    _ if whole.is_some() => {}
                    Some(true) if self.is_kid_of(child, current) => return natural,
                    None if !is_elsewhere() => {}
                    _ => return None,
                }
            }
            if whole.is_some() {
                offset += self.layout_of(current).location.y;
            }
            around = self.box_around(current);
        }
        match whole {
            // (the box `id` is around it)
            Some(whole) if around.is_some() => Some(whole + y - offset),
            _ => natural,
        }
    }

    /// Keeps the static positions that are in a part of the box `id`, whose top is at `top`.
    pub(super) fn add_statics(&mut self, id: NodeId, top: f32, unplaced: &[(NodeId, f32)]) {
        for &(child, y) in unplaced {
            if let Some(top) = self.static_top(child, id, top, y) {
                self.statics.found.insert(child, top);
            }
        }
    }

    /// Where an out-of-flow box is written: its static position is on one page.
    pub(super) fn take_static(&mut self, child: NodeId, id: NodeId, top: f32, y: f32) -> Option<f32> {
        let place = self.static_top(child, id, top, y);
        self.statics.found.remove(&child);
        place
    }
}
