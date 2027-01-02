//! Stacks: flex and grid containers whose items are below each other, one in a line.
//!
//! A flex container with `flex-direction: column` and a grid with one column are fragmented like a block container:
//! their items are in the flow that the container is in, with the breaks and the gaps between them
//! ([`super::flow`]), and a page has the items of its window ([`super::window`]). So the paginator sees the paragraphs, the
//! tables, the footnotes and the floats in them as it sees the ones of any other box. It differs from a block container in
//! that the margins of the items do not collapse, and that there can be a `gap`.
//!
//! What an item is as wide as can depend on its content (`align-items: center`). An item that a page has a part of
//! is as wide as it is as a whole, for the width of this page ([`UmbruchTree::fits_content`]).

use super::tree::{Content, UmbruchTree, node_is_out_of_flow};
use taffy::style::{AlignItemsKeyword, FlexDirection, FlexWrap, GridPlacement, GridTemplateComponent, RepetitionCount};
use taffy::tree::NodeId;

impl UmbruchTree<'_, '_> {
    /// Whether the items of a flex or grid container are below each other in the order of the document, each in a
    /// line that is as high as the item, so that a part of them is laid out as it is in the whole container.
    pub(super) fn is_stack(&self, id: NodeId) -> bool {
        let node = self.node(id);
        let style = &node.style;
        if node.content != Content::Blocks || node.orthogonal || node.flow.is_vertical() {
            return false;
        }
        match style.display {
            taffy::Display::Flex => style.flex_direction == FlexDirection::Column && style.flex_wrap == FlexWrap::NoWrap,
            taffy::Display::Grid => self.has_one_column(id),
            _ => false,
        }
    }

    /// Whether a grid has one column, whose width does not depend on the items, and rows that are as high as they are.
    fn has_one_column(&self, id: NodeId) -> bool {
        let style = &self.node(id).style;
        let (columns, rows) = (&style.grid_template_columns, &style.grid_template_rows);
        // (a column that is `auto` is as wide as the grid if it is stretched)
        let stretched = matches!(
            style.justify_content.keyword,
            taffy::AlignContentKeyword::Normal | taffy::AlignContentKeyword::Stretch
        );
        let of_grid = |track: &taffy::TrackSizingFunction| {
            let (least, most) = (track.min_sizing_function().into_raw(), track.max_sizing_function().into_raw());
            most.is_fr() || (stretched && most.is_auto()) || (least.is_length_or_percentage() && most.is_length_or_percentage())
        };
        let one_column = match columns.as_slice() {
            [] => style.grid_auto_columns.first().map_or(stretched, of_grid),
            [GridTemplateComponent::Single(track)] => of_grid(track),
            [GridTemplateComponent::Repeat(repeat)] => {
                repeat.count == RepetitionCount::Count(1) && repeat.tracks.len() == 1 && of_grid(&repeat.tracks[0])
            }
            _ => false,
        };
        // (without a height of the grid the first two are as high as the items in them, too)
        let as_high = |track: &taffy::TrackSizingFunction| {
            let most = track.max_sizing_function();
            track.min_sizing_function().is_intrinsic() && most.is_intrinsic() && !most.is_fit_content()
        };
        let rows_as_high = style.grid_auto_rows.iter().all(as_high)
            && rows.iter().all(|row| matches!(row, GridTemplateComponent::Single(track) if as_high(track)));
        let placed = |line: &taffy::Line<GridPlacement<String>>| line.start != GridPlacement::Auto || line.end != GridPlacement::Auto;
        one_column
            && rows_as_high
            && style.grid_template_areas.as_ref().is_none_or(|areas| areas.column_count <= 1)
            && matches!(style.grid_auto_flow, taffy::GridAutoFlow::Row | taffy::GridAutoFlow::RowDense)
            && self.nodes.children(id).filter(|&item| !node_is_out_of_flow(self, item)).all(|item| {
                let item = &self.node(item).style;
                !placed(&item.grid_row) && !placed(&item.grid_column)
            })
    }

    /// Whether the items of a stack are somewhere else, or are higher, if it is higher than they are.
    pub(super) fn shares_height(&self, stack: NodeId) -> bool {
        use taffy::AlignContentKeyword::{FlexStart, Normal, Start, Stretch};
        let style = &self.node(stack).style;
        let items = || self.nodes.children(stack).filter(|&item| !node_is_out_of_flow(self, item)).map(|item| self.item_style(item));
        match style.display {
            taffy::Display::Flex => {
                !matches!(style.justify_content.keyword, Normal | Stretch | Start | FlexStart)
                    || items().any(|item| item.flex_grow > 0.0 || item.margin.top.is_auto() || item.margin.bottom.is_auto())
            }
            // (its rows are stretched)
            taffy::Display::Grid => !matches!(style.align_content.keyword, Start | FlexStart),
            _ => false,
        }
    }

    /// Whether the width of an item of a stack may be the one of its content.
    pub(super) fn fits_content(&self, stack: NodeId, item: NodeId) -> bool {
        let (container, item) = (&self.node(stack).style, self.item_style(item));
        let (all, own) = if container.display == taffy::Display::Flex {
            (container.align_items, item.align_self)
        } else {
            (container.justify_items, item.justify_self)
        };
        let stretched = matches!(own.unwrap_or(all).keyword, AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch)
            && !item.margin.left.is_auto()
            && !item.margin.right.is_auto()
            && !item.item_is_replaced;
        !stretched && !item.size.width.into_raw().is_length_percentage_or_calc()
    }
}
