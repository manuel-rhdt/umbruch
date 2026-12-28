//! The footnotes of the document: where they are called for, and which page or columns they are for.
//!
//! A note is at the bottom of what its text is broken into pages or columns by. A call in the content of a container with
//! columns has its note at the bottom of the column that it is in, unless the note says that it is for the page
//! (`float-reference: page`), and every other call has it in the footnote area of the page. The kernel of the pages and the one
//! of the columns of every container are each only told about the calls of their own notes ([`Owner`]).

use super::flow::Flow;
use super::tree::{UmbruchTree, node_id};
use crate::style::properties::computed::ComputedValues;
use crate::style::properties::specified::{self, FloatReference};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::rc::Rc;
use std::sync::Arc;
use taffy::tree::NodeId;
use umbruch_paginate::{BoxRef, FootnoteCall, FootnotePolicy, ParId};

/// What has a footnote at its bottom: the columns of this container, or else the page.
pub(super) type Owner = Option<BoxRef>;

/// The calls in the text of a box, each with the number of break points up to the one in front of it. A call is on the line
/// that reaches its first character, whichever lines the paragraph has.
pub(super) type Anchors = Vec<(usize, FootnoteCall)>;

/// The footnotes of a document. (All layout services of it have the same.)
#[derive(Default)]
pub(super) struct Notes {
    /// The calls in the paragraphs of the flow.
    paragraphs: HashMap<ParId, Anchors>,
    /// The calls in the text of a box, by the box. The ones of the paragraphs of the flow are here, too.
    texts: HashMap<NodeId, Anchors>,
    /// The content of every note.
    pub flows: HashMap<BoxRef, Rc<Flow>>,
    owners: HashMap<BoxRef, Owner>,
    /// What has notes.
    owning: HashSet<Owner>,
    /// The style of the footnote area of a column: the one of the pages that no selector is about.
    column_area: Option<Arc<ComputedValues>>,
}

impl Notes {
    /// `notes`: by the element that calls for a note, the box of it.
    pub fn new(tree: &mut UmbruchTree, flow: &Flow, notes: Vec<(specs::Entity, BoxRef)>, column_area: Option<Arc<ComputedValues>>) -> Self {
        let mut found = Notes { column_area, ..Notes::default() };
        for &(_, note) in &notes {
            let node = tree.nodes.id_for_box(note);
            found.flows.insert(note, Rc::new(super::flow::extract_note(tree, node)));
        }
        let mut notes: HashMap<_, _> = notes.into_iter().collect();
        // (the text of any box: the cells of a table may have no paragraph of the flow)
        let ids: Vec<_> = tree.nodes.iter().map(|node| node.entity).collect();
        for entity in ids {
            if notes.is_empty() {
                break;
            }
            let Some(ifc) = tree.inline_ctxs.get(entity) else { continue };
            let calls: Vec<_> = ifc
                .elements
                .iter()
                .enumerate()
                .filter_map(|(index, call)| notes.remove(call).map(|body| (index, body)))
                .collect();
            if calls.is_empty() {
                continue;
            }

            // Match source positions rather than line numbers. A break at byte zero of the
            // call is in front of it. A break after the first character is behind it.
            let positions: Vec<_> = ifc
                .view(tree.break_points)
                .break_points
                .iter()
                .map(|point| (point.element as usize, point.char_index))
                .collect();
            let columns = columns_around(tree, flow, node_id(entity));
            let mut anchors = vec![];
            for (index, body) in calls {
                let after_call = positions.partition_point(|&position| position <= (index, 0));
                let style = tree.computed_values.get(tree.node(tree.nodes.id_for_box(body)).entity);
                let policy = match style.map(|style| style.page.footnote_policy) {
                    None | Some(specified::FootnotePolicy::Auto) => FootnotePolicy::Auto,
                    Some(specified::FootnotePolicy::Line) => FootnotePolicy::Line,
                    Some(specified::FootnotePolicy::Block) => FootnotePolicy::Block,
                };
                let for_page = style.is_some_and(|style| style.page.float_reference == FloatReference::Page);
                let owner = columns.filter(|_| !for_page);
                found.owners.insert(body, owner);
                found.owning.insert(owner);
                anchors.push((after_call, FootnoteCall { note: body, policy }));
            }
            found.texts.insert(node_id(entity), anchors);
        }
        for (par, id) in flow.paragraphs.iter().enumerate() {
            if let Some(anchors) = found.texts.get(id) {
                found.paragraphs.insert(ParId(par as u32), anchors.clone());
            }
        }
        found
    }

    /// Whether the page or the columns of a container have footnotes.
    pub fn has(&self, owner: Owner) -> bool {
        self.owning.contains(&owner)
    }

    pub fn is_of(&self, note: BoxRef, owner: Owner) -> bool {
        self.owners.get(&note) == Some(&owner)
    }

    /// The calls in a paragraph of the flow, for any page or column.
    pub fn in_paragraph(&self, par: ParId) -> &[(usize, FootnoteCall)] {
        self.paragraphs.get(&par).map_or(&[], |calls| calls)
    }

    /// The calls in the text of a box, for any page or column.
    pub fn in_text(&self, id: NodeId) -> &[(usize, FootnoteCall)] {
        self.texts.get(&id).map_or(&[], |calls| calls)
    }

    /// The footnote area of columns that are `inline` wide, on pages that are `page_height` high. (That height is what a
    /// `max-height` in percent refers to: the one of a column follows from its content.)
    pub fn column_area(&self, inline: f32, page_height: f32) -> Option<super::paginate::FootnoteBox> {
        let spec = umbruch_paginate::PageSpec { inline_size: inline, block_size: page_height };
        self.column_area.as_ref().map(|style| super::paginate::FootnoteBox::new(style, spec))
    }
}

/// The container that breaks the text of a box into columns, if there is one: the innermost one around it. (A box that spans the
/// columns of a container is in none of them.)
fn columns_around(tree: &UmbruchTree, flow: &Flow, text: NodeId) -> Owner {
    let parent = |id: NodeId| flow.parents[tree.nodes.slot(id)];
    let mut inside = text;
    let mut around = Some(text);
    while let Some(id) = around {
        if tree.node(id).columns.is_some() {
            let inner = tree.content_of(id);
            let mut boxes = std::iter::successors((inside != id).then_some(inside), |&inside| parent(inside).filter(|&around| around != id));
            if !boxes.any(|inside| inner.as_ref().is_some_and(|inner| inner.spanners.iter().any(|&(_, spanner)| spanner == inside))) {
                return Some(tree.nodes.box_ref(id));
            }
            inside = id;
        }
        around = parent(id);
    }
    None
}
