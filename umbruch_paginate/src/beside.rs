//! The floats beside the text (`float: left` and `right`) on the page that is walked.
//!
//! Where such a float is depends on the page: on what is in front of it there, and on the other
//! floats that are there. The kernel walks the text of the page and asks the layout service to
//! place every float, and every box that clears floats or avoids them, at the height that the
//! text has come to ([`LayoutService::place_float`](crate::LayoutService::place_float) and
//! [`place_box`](crate::LayoutService::place_box), CSS 2, 9.5). It breaks the lines for the room
//! that the floats leave there.

use crate::flow::{BoxRef, Item};
use crate::store::{Chain, Chains};

/// A float beside the text: its margin box. The block direction is measured from the top of the page
/// or, where a paragraph is asked for its lines, from the top of its first line. The inline direction
/// is measured from the edge of the box that the formatting context belongs to.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PlacedFloat {
    pub node: BoxRef,
    pub left: f32,
    pub right: f32,
    pub top: f64,
    pub bottom: f64,
}

/// Where a box is placed that clears floats or avoids them.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PlacedBox {
    /// The top of its border box: where it was asked for, or below that.
    pub top: f64,
    /// The width of its content box, if the floats leave it another one than it has without
    /// floats. Its content is then asked for as a subtree of this width.
    pub inline: Option<f32>,
    /// Whether it is below all the floats because it, or its first line, has no room beside them,
    /// though it does not clear them.
    pub no_room: bool,
}

/// What the text is laid out in: the page, or a box on it that has a width of its own.
#[derive(Debug, Copy, Clone, PartialEq, Default)]
pub struct Scope {
    pub root: Option<BoxRef>,
    /// The width of the page, or of the content box of `root`.
    pub inline: f32,
}

/// What a page does with a paragraph or a box because of the floats beside it: the entries of an
/// item are the floats that its lines are broken for, or one without a float for a box: for one that
/// starts a formatting context where there are floats, with the width of its content
/// ([`PlacedBox::inline`]), and for one that is moved below the floats ([`PlacedBox::no_room`]).
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Beside {
    pub item: usize,
    /// What the item is laid out in.
    pub scope: Scope,
    pub float: Option<PlacedFloat>,
    pub inline: Option<f32>,
    /// How far the box is below the one in front of it, if the floats move it down.
    pub gap: Option<f64>,
    /// Whether the box goes below all the floats ([`PlacedBox::no_room`]).
    pub no_room: bool,
}

/// What is around a formatting context that the walk is in: a float, or a box of the text.
#[derive(Debug, Copy, Clone)]
pub(crate) struct Frame {
    /// The float that the walk is in, and where the text beside it goes on.
    pub float: Option<PlacedFloat>,
    pub used: f64,
    pub pending: f64,
    pub leading: bool,
    /// The formatting context around it.
    pub scope: Scope,
    pub floats: Chain<PlacedFloat>,
}

/// The formatting contexts of the flow: the items that start and end each, the outer ones first.
pub(crate) fn contexts(items: &[Item], found: &mut Vec<(usize, usize)>) {
    found.clear();
    let mut open = vec![];
    for (item, entry) in items.iter().enumerate() {
        match entry {
            Item::FloatStart { .. } | Item::Enter { .. } => {
                open.push(found.len());
                found.push((item, items.len()));
            }
            Item::FloatEnd | Item::Leave => {
                if let Some(index) = open.pop() {
                    found[index].1 = item;
                }
            }
            _ => {}
        }
    }
}

fn rounded(x: f64) -> i64 {
    (x * 64.0).round() as i64
}

/// Whether two lists of floats are the same for what is below `used`.
pub(crate) fn same_floats(floats: &Chains<PlacedFloat>, a: Chain<PlacedFloat>, b: Chain<PlacedFloat>, used: f64) -> bool {
    if a.is_empty() && b.is_empty() {
        return true;
    }
    let below = |list| floats.rev(list).filter(move |float: &PlacedFloat| rounded(float.bottom) > rounded(used));
    below(a).map(key).eq(below(b).map(key))
}

fn key(float: PlacedFloat) -> (BoxRef, i64, i64, i64) {
    (float.node, rounded(f64::from(float.left)), rounded(float.top), rounded(float.bottom))
}

pub(crate) fn same_frames(frames: &Chains<Frame>, floats: &Chains<PlacedFloat>, a: Chain<Frame>, b: Chain<Frame>) -> bool {
    if a.is_empty() && b.is_empty() {
        return true;
    }
    let mut left = frames.rev(a);
    let mut right = frames.rev(b);
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) => {
                let same = rounded(a.used) == rounded(b.used)
                    && rounded(a.pending) == rounded(b.pending)
                    && a.leading == b.leading
                    && a.scope == b.scope
                    && a.float.map(|float| rounded(float.top)) == b.float.map(|float| rounded(float.top))
                    && same_floats(floats, a.floats, b.floats, a.used);
                if !same {
                    return false;
                }
            }
            _ => return false,
        }
    }
}
