//! Box layout with [Taffy](https://github.com/DioxusLabs/taffy).
//!
//! Taffy computes the sizes and positions of all boxes (block, flex and grid containers and
//! absolutely positioned boxes). Umbruch keeps doing what Taffy cannot do: inline content is
//! broken into lines by [`InlineFormattingContext`]. The pages are chosen by the kernel of
//! `umbruch_paginate`, and every page is laid out for its own geometry (see `docs/pagination.md`).
//!
//! The result is written to the same components the rest of the layout pipeline reads:
//! [`Position`] (content box in document coordinates), [`Decoration`], the [`TextList`] of the
//! paginator and the [`AbsoluteGroups`].

mod collapse;
mod columns;
mod fragmentainer;
mod lanes;
mod limits;
mod flow;
mod heights;
mod paginate;
mod beside;
mod replaced;
mod rows;
mod lines;
mod notes;
mod service;
mod stack;
mod statics;
mod style;
mod subtree;
mod table;
mod tree;
mod window;

use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;

use specs::{Entities, Entity, Join, ReadStorage, World, WorldExt, WriteStorage};
use taffy::geometry::{Point, Size};
use taffy::style::AvailableSpace;
use taffy::tree::NodeId;
use taffy::ResolveOrZero;

use crate::layout::components::{
    AbsoluteGroup, AbsoluteGroups, BlockLevelElement, Decoration, EdgeValues, ImageBox, IntrinsicSize,
    Position, TableCellSpan, TableColumns, TextList, TextRun, ZIndex,
};
use crate::layout::fragments::{Fragment as LayoutFragment, FragmentId, FragmentKind, FragmentTree};
use crate::layout::inline::InlineFormattingContext;
use crate::layout::inline_size::decoration_colors;
use crate::ecs_hierarchy::{self, Hierarchy, WriteHierarchy};
use crate::style::properties::computed::{ComputedValues, PixelLength, TextAlign};

use crate::layout::writing_mode::Flow;
use tree::{Content, UmbruchTree, LayoutNodes, Node, lines_between};
use fragmentainer::{Chosen, Flowing, Fragmentainer};

/// Distance between the z indices of boxes at different levels of nested absolutely positioned
/// boxes. Absolutely positioned boxes are painted on top of the in-flow content.
const ABS_Z_STEP: i64 = 100000;

/// A relatively positioned box is painted in the layer of the positioned boxes, on top of the
/// in-flow content that follows it. The depth of the boxes in it adds to the step, so it has to
/// be bigger than the depth of any tree, and it is smaller than [`ABS_Z_STEP`] to leave room
/// for the absolutely positioned boxes above.
const REL_Z_STEP: i64 = 1000;

/// Hooks for the tests of the layout service: a test can ask the service questions in front of
/// the pagination and behind it (before the pages are laid out), in the middle of a real layout.
#[cfg(test)]
pub(super) mod probe {
    use super::service::TreeService;
    use std::cell::RefCell;

    pub type Hook = Box<dyn FnOnce(&mut TreeService<'_, '_, '_>)>;

    /// A solver that the tests give to the layout instead of the exact one.
    pub type Solve = Box<dyn for<'k, 'a> FnOnce(&'k mut umbruch_paginate::Kernel<'a>) -> umbruch_paginate::Solution>;

    thread_local! {
        pub static BEFORE: RefCell<Option<Hook>> = const { RefCell::new(None) };
        pub static AFTER: RefCell<Option<Hook>> = const { RefCell::new(None) };
        pub static SOLVE: RefCell<Option<Solve>> = const { RefCell::new(None) };
    }

    pub fn call(which: &'static std::thread::LocalKey<RefCell<Option<Hook>>>, service: &mut TreeService<'_, '_, '_>) {
        if let Some(hook) = which.with(|hook| hook.borrow_mut().take()) {
            hook(service);
        }
    }
}

pub struct TaffyBlockLayout {
    pub root_entity: Entity,
    pub page_width: PixelLength,
    pub page_height: PixelLength,
    pub margin: EdgeValues<PixelLength>,
    /// Make the page as wide as the content (the max-content width of the root, which is what
    /// shrink-to-fit comes to when nothing limits it), instead of `page_width`: for a document
    /// that is cropped to its content.
    pub shrink_wrap: bool,
}

/// A float on a page or in a column, laid out.
#[derive(Debug, Clone, Copy)]
struct PlacedFloat {
    id: NodeId,
    side: umbruch_paginate::FloatSide,
    /// The margins of the float, and the extent of its margin box.
    margin: taffy::geometry::Rect<f32>,
    outer: f32,
}

/// What the kernel has chosen for a page.
struct PlannedPage {
    start: umbruch_paginate::PageStart,
    /// Where the page starts and ends in the flow.
    from: umbruch_paginate::Position,
    to: umbruch_paginate::Position,
    fill: umbruch_paginate::PageFill,
    /// What is on the page of the containers that can be split.
    fragments: Vec<umbruch_paginate::PageFragment>,
    /// The ways to break the paragraphs of the page that are not the first.
    choices: Vec<umbruch_paginate::Choice>,
    /// The floats on the page.
    floats: Vec<(umbruch_paginate::BoxRef, umbruch_paginate::FloatSide)>,
    notes: Vec<umbruch_paginate::FootnoteFragment>,
    /// What the page does because of the floats beside its text.
    beside: Vec<umbruch_paginate::Beside>,
}

/// The part of a box on one page.
struct Fragment {
    occurrence: FragmentId,
    position: Position,
    decoration: Decoration,
    /// Whether the box has ended on a page in front, and only its content goes on.
    ended: bool,
}

impl TaffyBlockLayout {
    pub fn run(self, world: &mut World) -> Result<(), String> {
        self.run_sized(world).map(|_| ())
    }

    /// Lays out the pages and returns the width of the page: `page_width`, or the width of the
    /// content if the layout is to `shrink_wrap` it.
    pub fn run_sized(self, world: &mut World) -> Result<PixelLength, String> {
        let (page_width, repeated_rows) = self.make_pages(world)?;
        crate::layout::copies::finish_rows(world, repeated_rows);
        Ok(page_width)
    }

    /// Also returns the header and footer rows that the pages repeat.
    fn make_pages(self, world: &mut World) -> Result<(PixelLength, Vec<crate::layout::copies::Repetition>), String> {
        world.register::<Position>();
        world.register::<Decoration>();
        world.register::<IntrinsicSize>();
        world.register::<ImageBox>();
        ecs_hierarchy::register(world);
        ecs_hierarchy::register_relation::<tree::TaffyHierarchy>(world);
        world.register::<InlineFormattingContext>();
        world.register::<TextRun>();
        world.register::<crate::layout::components::FootnoteCall>();
        world.register::<crate::layout::components::FootnoteAreaBox>();
        world.register::<crate::layout::components::VerticalAlignment>();
        world.register::<crate::layout::components::StaticAnchor>();
        world.register::<crate::layout::components::CanvasSize>();
        world.register::<TableCellSpan>();
        world.register::<TableColumns>();
        world.register::<crate::layout::components::Fragmented>();
        world.register::<crate::layout::components::DecorationFragment>();
        world.register::<crate::layout::components::ColumnRule>();
        world.entry::<TextList>().or_insert_with(Default::default);
        world.entry::<FragmentTree>().or_insert_with(Default::default);
        world.entry::<crate::layout::components::ExtraPaintFlow>().or_insert_with(Default::default);
        world.insert(crate::layout::components::FixedBoxes::default());
        world
            .entry::<crate::layout::pages::PageMargins>()
            .or_insert_with(Default::default);
        world
            .entry::<crate::layout::pages::Pages>()
            .or_insert_with(Default::default);
        world
            .entry::<AbsoluteGroups>()
            .or_insert_with(Default::default);
        // (an empty store if the break points were not found, as in tests without text)
        world
            .entry::<crate::layout::inline::BreakPointStore>()
            .or_insert_with(Default::default);

        let entities = world.entities();
        let computed_values = world.read_storage::<ComputedValues>();
        let hierarchy = Hierarchy::fetch(world);
        let mut inline_ctxs = world.write_storage::<InlineFormattingContext>();
        let mut break_points = world.write_resource::<crate::layout::inline::BreakPointStore>();
        let mut intrinsic_sizes = world.write_storage::<IntrinsicSize>();
        let images = world.read_storage::<ImageBox>();
        let canvases = world.read_storage::<crate::layout::components::CanvasSize>();
        let page_margins = world.read_resource::<crate::layout::pages::PageMargins>();
        let text_runs = world.read_storage::<TextRun>();
        let aligns = world.read_storage::<crate::layout::components::VerticalAlignment>();
        let static_anchors = world.read_storage::<crate::layout::components::StaticAnchor>();
        let labelled_controls = world.read_storage::<crate::layout::components::LabelledControl>();
        let table_spans = world.read_storage::<TableCellSpan>();
        let table_columns = world.read_storage::<TableColumns>();

        let content_width = (self.page_width - self.margin.left - self.margin.right).to_px();
        let page_width_unmeasured = self.page_width;
        let mut tree = UmbruchTree {
            nodes: LayoutNodes::new(hierarchy, WriteHierarchy::fetch(world)),
            computed_values: &computed_values,
            inline_ctxs: &mut inline_ctxs,
            break_points: &mut break_points,
            intrinsic_sizes: &mut intrinsic_sizes,
            images: &images,
            canvases: &canvases,
            text_runs: &text_runs,
            aligns: &aligns,
            static_anchors: &static_anchors,
            labelled_controls: &labelled_controls,
            table_spans: &table_spans,
            table_columns: &table_columns,
            fallback_line_width: content_width.max(0.0),
            measuring_max_content: false,
            atom_probes: 0,
            side_floats: false,
            settles_heights: false,
            laid_out: false,
            cleared: vec![],
            fragmentainer: None,
            windowed: vec![],
            lines: HashMap::default(),
            flow: None,
            notes: Rc::default(),
            icb_height: 0.0,
            lowest_pages: vec![],
            flow_floats: vec![],
            lane_floats: vec![],
            layout_scope: None,
            hidden: vec![],
            plain_root: None,
            paragraph_variants: 0,
            variants_config: umbruch_paginate::Variants::default(),
            earlier_fragments: 3,
        };
        let root = tree.prepare_box(self.root_entity);
        let footnote_storage = world.read_storage::<crate::layout::components::FootnoteCall>();
        let mut footnotes = Vec::new();
        for (body, call) in (&entities, &footnote_storage).join() {
            let id = tree.prepare_box(body);
            footnotes.push((call.0, tree.nodes.box_ref(id)));
            tree.mark_orthogonal(id, Flow::HorizontalTb);
            tree.link_floats(id);
        }
        let mut fragment_tree = FragmentTree::default();
        let mut first_boxes = HashMap::default();
        let mut box_parents = vec![None; tree.nodes.len()];
        for node in tree.nodes.iter() {
            for child in tree.nodes.children(tree::node_id(node.entity)).chain(node.atoms.iter().copied()) {
                box_parents[tree.nodes.slot(child)] = Some(node.entity);
            }
        }

        // Capture tree order before pagination moves positioned boxes to their containing blocks.
        let mut box_order = vec![0; tree.nodes.len()];
        let mut pending: Vec<_> = footnotes.iter().rev().map(|(_, body)| tree.nodes.id_for_box(*body)).collect();
        pending.push(root);
        let mut order = 0;
        while let Some(id) = pending.pop() {
            box_order[tree.nodes.slot(id)] = order;
            order += 1;
            let node = tree.node(id);
            pending.extend(node.atoms.iter().copied().chain(tree.nodes.children(id)).rev());
        }

        tree.mark_orthogonal(root, crate::layout::writing_mode::Flow::HorizontalTb);
        // (the margins of a root with vertical lines are between it and the page, which is horizontal)
        if let Some(margin) = tree.node(root).item_style.as_ref().map(|style| style.margin) {
            tree.node_mut(root).style.margin = margin;
        }
        tree.link_floats(root);
        tree.mark_columns(root);
        if tree.side_floats {
            tree.find_beyond_floats(root);
            tree.collapse_margins(root, true);
        }
        let out_of_flow: Vec<bool> = tree.nodes.ids()
            .map(|id| tree::node_is_out_of_flow(&tree, id))
            .collect();
        let has_statics = tree.nodes.ids().any(|id| tree.is_at_static_place(id));

        // The copies of the fixed boxes are in no flow: they are laid out when the pages are known. (They were in the
        // tree until now to be prepared like the boxes that they are copies of.)
        let fixed_copies: HashMap<NodeId, Vec<NodeId>> = world
            .try_fetch::<crate::layout::copies::FixedCopies>()
            .iter()
            .flat_map(|copies| &copies.of)
            .map(|(&original, copies)| (tree::node_id(original), copies.iter().map(|&copy| tree::node_id(copy)).collect()))
            .collect();
        for &copy in fixed_copies.values().flatten() {
            if let Some(parent) = box_parents[tree.nodes.slot(copy)] {
                tree.nodes.remove_child(tree::node_id(parent), copy);
            }
        }

        tree.find_limits();
        tree.drop_indefinite_heights();
        // the flow of the document, and the geometry of the page at every place of it
        let mut flow = flow::extract(
            &mut tree,
            root,
            page_margins.rtl,
            Some((self.page_height - self.margin.top - self.margin.bottom).to_px()).filter(|_| self.page_height.to_px() > 0.0),
            self.shrink_wrap,
        );
        for &copy in fixed_copies.values().flatten() {
            flow.parents[tree.nodes.slot(copy)] = Some(root);
        }
        let flow = std::rc::Rc::new(flow);
        tree.flow = Some(flow.clone());
        tree.notes = Rc::new(notes::Notes::new(&mut tree, &flow, footnotes, page_margins.column_footnote_area.clone()));

        // (the containers with columns need the flow for that)
        tree.resolve_limits();

        // The width of the page of a document that is cropped: what the content needs. The root
        // is laid out once with no limit (the containers with columns need the flow for that), and
        // what it comes to is the width of the page.
        let page_width = if self.shrink_wrap {
            tree.clear_window();
            tree.measuring_max_content = true;
            taffy::compute_root_layout(
                &mut tree,
                root,
                Size {
                    width: AvailableSpace::MaxContent,
                    height: AvailableSpace::Definite(self.page_height.to_px()),
                },
            );
            tree.measuring_max_content = false;
            let layout = &tree.node(root).layout;
            let measured = layout.size.width + layout.margin.horizontal_axis_sum();
            tree.clear_window();
            PixelLength(measured.max(0.0))
        } else {
            page_width_unmeasured
        };
        tree.fallback_line_width = (page_width - self.margin.left - self.margin.right).to_px().max(0.0);
        let geometry = paginate::Geometry {
            margins: &page_margins,
            size: (page_width, self.page_height),
            margin: self.margin,
        };
        let group_elements = paginate::group_elements(&tree, &flow, &geometry.margins.keys);
        let classes = std::sync::Arc::new(paginate::Classes::new(&flow, &group_elements));
        let first_class = classes.of(umbruch_paginate::Position::Item(0)).clone();
        let first_spec = geometry.spec(&geometry.context(0, &first_class));
        let problem = umbruch_paginate::Problem::new(geometry.table(classes.clone()), flow.items.clone())
            .with_repeats(flow.repeats.clone())
            .with_blank_end(flow.blank_from);
        // the pages choose among the ways to break the paragraphs that ask for it (`looseness`)
        let looseness = flow
            .paragraphs
            .iter()
            .map(|&paragraph| tree.computed_values.get(tree.node(paragraph).entity).map_or(0, |style| style.page.looseness as u32))
            .max()
            .unwrap_or(0);
        let tuning = Tuning::from_environment();
        let problem = problem.with_variants(looseness, tuning.variant_tolerance);
        let objective = umbruch_paginate::CssObjective { rtl: page_margins.rtl, line_tolerance: tuning.line_tolerance, columns: None };
        tree.paragraph_variants = looseness;
        tree.earlier_fragments = tuning.earlier_fragments;
        tree.variants_config = umbruch_paginate::Variants {
            extra: looseness,
            tolerance: tuning.variant_tolerance,
            line_tolerance: tuning.line_tolerance,
        };
        tree.icb_height = first_spec.block_size;
        tree.settle_open_heights(&flow.open);
        tree.lowest_pages = geometry.lowest_pages(&classes);

        // the header rows that the pages repeat inside of a table
        let headers: HashMap<NodeId, (NodeId, Fragmentainer)> = tree.nodes.ids()
            .filter(|&id| tree.node(id).content == Content::Table)
            .filter_map(|table| {
                let header = tree.repeated_header(table)?;
                let span = tree.node(header).span.as_ref()?;
                let whole = Fragmentainer::whole(window::Window { scope: span.scope, ..window::Window::over(span.start, span.end) });
                Some((table, (header, whole)))
            })
            .collect();
        // the footer rows that the pages repeat inside of a table
        let footers: HashMap<NodeId, (NodeId, Fragmentainer)> = tree.nodes.ids()
            .filter(|&id| tree.node(id).content == Content::Table)
            .filter_map(|table| {
                let footer = tree.repeated_footer(table)?;
                let span = tree.node(footer).span.as_ref()?;
                let whole = Fragmentainer::whole(window::Window { scope: span.scope, ..window::Window::over(span.start, span.end) });
                Some((table, (footer, whole)))
            })
            .collect();
        // choose the pages
        let before = crate::time::Instant::now();
        let side_floats = tree.side_floats;
        let mut service = service::TreeService::new(&mut tree, &flow, first_spec.block_size);
        #[cfg(test)]
        probe::call(&probe::BEFORE, &mut service);
        let mut planned: Vec<PlannedPage> = vec![];
        {
            use umbruch_paginate::Solver;
            let mut kernel = umbruch_paginate::Kernel::new(&problem, &mut service);
            #[cfg(test)]
            let custom = probe::SOLVE.with(|slot| slot.borrow_mut().take()).map(|solve| solve(&mut kernel));
            #[cfg(not(test))]
            let custom: Option<umbruch_paginate::Solution> = None;
            let solution = custom
                .unwrap_or_else(|| umbruch_paginate::ExactSolver::new(objective).solve(&mut kernel));
            let fills = kernel.realize(&solution).map_err(|error| format!("invalid pagination: {error:?}"))?;
            let end = umbruch_paginate::Position::Item(flow.items.len());
            for (page, fill) in fills.iter().enumerate() {
                let start = solution.pages[page];
                let finish = kernel.position(fill.end);
                let fragments = kernel.fragments(&start, fill.end).to_vec();
                let choices = kernel.choices(fill.choices).to_vec();
                let mut floats = kernel.float_boxes(fill.placed);
                floats.retain(|&(_, side)| side != umbruch_paginate::FloatSide::Footnote);
                let notes = kernel.footnote_fragments(fill.placed);
                let beside = if side_floats { kernel.beside(&start, fill).to_vec() } else { vec![] };
                planned.push(PlannedPage {
                    start,
                    from: kernel.position(start.at),
                    to: finish,
                    fill: *fill,
                    fragments,
                    choices,
                    floats,
                    notes,
                    beside,
                });
            }
            if fills.is_empty() {
                planned.push(PlannedPage {
                    start: solution.pages[0],
                    from: umbruch_paginate::Position::Item(0),
                    to: end,
                    fill: umbruch_paginate::PageFill {
                        end: solution.pages[0].at,
                        spec: first_spec,
                        kind: umbruch_paginate::PageKind::First,
                        index: 0,
                        used: 0.0,
                        room_beside: 0.0,
                        hyphen_end: umbruch_paginate::HyphenLimit::None,
                        hyphen_extent: 0.0,
                        end_kind: umbruch_paginate::BreakKind::Allowed,
                        orphan_violation: false,
                        widow_violation: false,
                        overflow: false,
                        passed_breaks: 0,
                        floats_left: false,
                        line_demerits: 0.0,
                        line_extent: 0.0,
                        choices: umbruch_paginate::ChoiceId::NONE,
                        floats_used: 0.0,
                        footnote_policy_violations: 0,
                        footnote_start_delay: 0,
                        footnote_penalty: 0,
                        end_margin: 0.0,
                        repeated: 0.0,
                        placed: umbruch_paginate::FloatList::NONE,
                        carry: umbruch_paginate::FloatList::NONE,
                    },
                    fragments: vec![],
                    choices: vec![],
                    floats: vec![],
                    notes: vec![],
                    beside: vec![],
                });
            }
        }
        // the pages with everything that they are cut into, in the layouts that they were planned with
        let pages: Vec<Fragmentainer> = planned
            .iter()
            .map(|page| {
                let inline = page.fill.spec.inline_size;
                let document = Flowing { items: &flow.items, leaves: &flow.leaves, scope: umbruch_paginate::Scope { root: None, inline } };
                let chosen = Chosen {
                    start: page.from,
                    end: page.to,
                    block_size: page.fill.spec.block_size,
                    choices: &page.choices,
                    beside: &page.beside,
                    fragments: &page.fragments,
                };
                service.fragmentainer(document, chosen)
            })
            .collect();
        #[cfg(test)]
        probe::call(&probe::AFTER, &mut service);
        log::info!("TIMED: paginate {:?}", before.elapsed());
        log::debug!("{} pages, laid out for {} widths", planned.len(), service.galleys());
        let before = crate::time::Instant::now();

        let mut page_contexts: Vec<crate::layout::pages::PageContext> = vec![];
        let mut fragments: HashMap<Entity, Vec<Fragment>> = HashMap::default();
        let mut repeated_rows = vec![];
        let mut fixed_boxes: Vec<(NodeId, usize, Point<f32>)> = vec![];
        let mut rules: Vec<Rule> = vec![];
        let mut footnote_areas = vec![];
        let mut line_stats = LineStats::default();
        let mut open_heights = heights::OpenHeights::new(&flow, |id| service.tree.nodes.slot(id));
        let reporting = PAGINATION_REPORT.load(std::sync::atomic::Ordering::Relaxed);
        let mut pages_report: Vec<serde_json::Value> = vec![];
        let mut positions = world.write_storage::<Position>();
        let mut decorations = world.write_storage::<Decoration>();
        let mut text_list_resource = world.write_resource::<TextList>();
        let mut extra_paint_flow = world.write_resource::<crate::layout::components::ExtraPaintFlow>();
        let mut groups_resource = world.write_resource::<AbsoluteGroups>();
        // the number of every page in the page groups that it is part of
        let page_groups = paginate::group_positions(
            &group_elements,
            &planned.iter().map(|page| (page.start.index, page.from, page.to)).collect::<Vec<_>>(),
        );
        // (the boxes that the pages can decide something about because of the floats beside the text)
        let beside_floats: Vec<NodeId> = if side_floats { service.tree.nodes.ids().collect() } else { vec![] };
        // What writes what is laid out for a page.
        macro_rules! writer {
            ($tree:expr, $within:expr, $page:expr, $bottom:expr, $top_floats:expr, $log:expr) => {{
                let UmbruchTree {
                    nodes, inline_ctxs, break_points, lines, text_runs, aligns, intrinsic_sizes, paragraph_variants, icb_height, ..
                } = $tree;
                Writer {
                    nodes,
                    out_of_flow: &out_of_flow,
                    entities: &entities,
                    computed_values: &computed_values,
                    inline_ctxs,
                    break_points,
                    text_runs,
                    aligns,
                    intrinsic_sizes,
                    line_cache: lines,
                    page_height: *icb_height,
                    paragraph_variants: *paragraph_variants,
                    positions: &mut positions,
                    decorations: &mut decorations,
                    text_list: &mut text_list_resource.list,
                    extra_paint_flow: &mut extra_paint_flow.0,
                    groups: &mut groups_resource.groups,
                    group_stack: vec![],
                    last_flow_entity: None,
                    within: $within,
                    depth: 0,
                    page: $page,
                    page_bottom: $bottom,
                    fragments: &mut fragments,
                    fragment_tree: &mut fragment_tree,
                    first_boxes: &mut first_boxes,
                    box_parents: &box_parents,
                    flow_parents: &flow.parents,
                    box_order: &box_order,
                    fragment_parent: None,
                    hoisted: None,
                    headers: &headers,
                    footers: &footers,
                    repeating: None,
                    cell_edges: HashMap::default(),
                    repetitions: &mut repeated_rows,
                    fixed_boxes: &mut fixed_boxes,
                    float_shift: (root, $top_floats),
                    overlay: None,
                    rules: &mut rules,
                    line_stats: &mut line_stats,
                    paragraphs_log: $log,
                    cut_cell: None,
                    footnote_areas: &mut footnote_areas,
                    column_footnote_area: page_margins.column_footnote_area.as_deref(),
                    statics: statics::StaticPlaces::new(has_statics),
                    open_heights: &mut open_heights,
                }
            }};
        }
        for (number, (page, mut within)) in planned.iter().zip(pages).enumerate() {
            let PlannedPage { start, from, to, fill, fragments: on_page, choices, floats, notes, .. } = page;
            // the pages that a break to a left or right page left empty
            while page_contexts.len() < start.index {
                let index = page_contexts.len();
                page_contexts.push(crate::layout::pages::PageContext {
                    index,
                    name: None,
                    rtl: page_margins.rtl,
                    groups: vec![],
                    blank: true,
                });
            }
            let class = classes.of(*from).clone();
            let context = geometry.context(start.index, &class);
            let (edges, _) = geometry.of_page(&context);
            let spec = geometry.spec(&context);
            let has_footnotes = !notes.is_empty();
            let area = has_footnotes.then(|| geometry.footnote_area(&context, spec)).flatten();
            let note_width = area.as_ref().map_or(spec.inline_size, |(_, area)| area.measure.inline_size);
            let note_parts: Vec<_> = notes.iter().map(|&note| Rc::new(service.note_part(note, note_width))).collect();
            let tree = &mut *service.tree;
            let placed_notes: Vec<_> = notes.iter().zip(&note_parts).map(|(note, part)| {
                let id = tree.nodes.id_for_box(note.note);
                let layout = tree.layout_footnote(id, note_width, part.clone());
                (id, layout)
            }).collect();
            // The floats of the page are laid out on their own for the width of the page. They
            // are in the order of the flow, the ones that waited first.
            let mut placed_floats: Vec<PlacedFloat> = vec![];
            for &(node, side) in floats {
                let id = tree.nodes.id_for_box(node);
                let laid_out = tree.layout_float(id, spec.inline_size, tree.icb_height);
                placed_floats.push(PlacedFloat { id, side, margin: laid_out.margin, outer: laid_out.outer_height() });
            }
            let floats_height = |side| -> f32 {
                placed_floats.iter().filter(|placed| placed.side == side).map(|placed| placed.outer).sum()
            };
            let top_floats = floats_height(umbruch_paginate::FloatSide::Top);
            let bottom_floats = floats_height(umbruch_paginate::FloatSide::Bottom);
            let footnotes: f32 = placed_notes.iter().map(|(_, note)| note.outer_height()).sum();
            let area_overhead = area.as_ref().map_or(0.0, |(_, area)| area.measure.overhead);
            // The margins at the end of the document do not make a page of their own: where there is no
            // room for them, they are discarded, like the ones in front of a page break.
            // (the text of the page is what is left of it next to the floats)
            let text_used = fill.used - fill.floats_used - fill.repeated;
            let room = spec.block_size - top_floats - bottom_floats - footnotes - area_overhead - fill.repeated;
            within.window.at_end &= text_used + fill.end_margin <= room;
            let within = Rc::new(within);
            tree.enter(within.clone(), root, &beside_floats);
            tree.layout_root(
                root,
                Size {
                    width: AvailableSpace::Definite(spec.inline_size),
                    height: AvailableSpace::Definite(spec.block_size),
                },
            );
            let notes_only = has_footnotes && from == to;
            // (with the margin at the top, which the paginator counts; the one at the bottom takes no
            // room of a page)
            let layout = &tree.node(root).layout;
            let (root_location, root_height) = (layout.location, layout.margin.top + layout.size.height);
            let height = if notes_only { 0.0 } else { root_height };
            let bottom = spec.block_size - bottom_floats - footnotes - area_overhead;
            // Keep the text and notes separate even if an indivisible note overflows the page.
            let bottom = if has_footnotes && fill.overflow { bottom.max(top_floats + height) } else { bottom };
            let bottom = edges.top.to_px() + bottom;
            // (the header rows that a table repeats push down what follows them)
            // (and the text can go on below the end of the boxes around it that have a height)
            let is_too_low = height < text_used - 0.5 && !tree.has_open_height();
            if !fill.overflow && (is_too_low || height > text_used + fill.end_margin + fill.repeated + 0.5) {
                log::warn!(
                    "page {} has {height} of text, but the paginator counted {text_used}",
                    start.index + 1,
                );
            }
            // A box that does not fit on a page and has no break in it is not split: what is
            // below the bottom of the page is laid out but is not on the page.
            if fill.overflow && height > spec.block_size + 0.5 {
                log::warn!(
                    "page {} has {height} of content on a page of {} high: the content below the \
                     page is not printed (a box taller than a page is not split)",
                    start.index + 1,
                    spec.block_size
                );
            }
            let mut paragraphs_log: Vec<serde_json::Value> = vec![];
            let report = reporting.then_some(());
            // (the text ends above the floats at the bottom of the page)
            let log = report.as_ref().map(|_| &mut paragraphs_log);
            let mut writer = writer!(tree, &within, start.index, bottom, top_floats, log);
            // The floats at the top of the page, in order, then the text below them, then the floats
            // at the bottom, which end at the bottom of the content area of the page (the order
            // is the one of reading).
            let write_floats = |writer: &mut Writer, side, x, mut y: f32| -> Result<(), String> {
                for placed in placed_floats.iter().filter(|placed| placed.side == side) {
                    let origin = Point { x: x + placed.margin.left, y: y + placed.margin.top };
                    writer.write_box(placed.id, origin, Flow::HorizontalTb, 1, 0)?;
                    y += placed.outer;
                }
                Ok(())
            };
            write_floats(&mut writer, umbruch_paginate::FloatSide::Top, edges.left.to_px(), edges.top.to_px())?;
            // The initial containing block, which the root is in, is at the top left corner of the
            // content area of the page, below the floats at its top.
            if !notes_only {
                writer.write_box(
                    root,
                    Point {
                        x: edges.left.to_px() + root_location.x,
                        y: edges.top.to_px() + top_floats + root_location.y,
                    },
                    Flow::HorizontalTb,
                    1,
                    0,
                )?;
            }
            write_floats(
                &mut writer,
                umbruch_paginate::FloatSide::Bottom,
                edges.left.to_px(),
                bottom,
            )?;
            let mut note_origin = Point { x: edges.left.to_px(), y: bottom + bottom_floats };
            let area_entity = area.map(|(style, area)| writer.open_footnote_area(style, &area, &mut note_origin, footnotes, 1));
            for ((id, note), part) in placed_notes.into_iter().zip(&note_parts) {
                writer.within = part;
                let origin = Point { x: note_origin.x + note.margin.left, y: note_origin.y + note.margin.top };
                writer.write_box(id, origin, Flow::HorizontalTb, 1, 0)?;
                note_origin.y += note.outer_height();
            }
            if let Some(entity) = area_entity {
                writer.emit(BlockLevelElement::ContainerEnd(entity));
            }
            if reporting {
                let containers: Vec<serde_json::Value> = on_page
                    .iter()
                    .filter_map(|fragment| {
                        let plan = within.columns(service.tree.nodes.id_for_box(fragment.container))?;
                        Some(serde_json::json!({
                            "container": fragment.container.0,
                            "starts_in_container": fragment.from.is_some(),
                            "ends_in_container": fragment.end.is_some(),
                            "available": fragment.room.available,
                            "height": plan.height,
                            "columns": plan.used,
                        }))
                    })
                    .collect();
                pages_report.push(page_report(start, from, to, fill, on_page, choices, &objective, &flow, std::mem::take(&mut paragraphs_log), containers, number + 1 == planned.len()));
            }
            page_contexts.push(crate::layout::pages::PageContext { groups: page_groups[number].clone(), ..context });
        }
        if reporting {
            let report = serde_json::json!({
                "tuning": {
                    "line_tolerance": tuning.line_tolerance,
                    "variant_tolerance": tuning.variant_tolerance,
                    "looseness": looseness,
                },
                "items": flow.items.len(),
                "lines": {
                    "count": line_stats.lines,
                    "mean_badness": line_stats.badness / line_stats.lines.max(1) as f64,
                    "worst_badness": line_stats.worst,
                    "over_100": line_stats.loose,
                },
                "pages": pages_report,
            });
            if let Ok(mut slot) = PAGINATION_JSON.lock() {
                *slot = serde_json::to_string_pretty(&report).ok();
            }
        }
        // Every page has the fixed boxes (the ones in another fixed box with it). The pages whose content areas are as large
        // as the one that a box is laid out for repeat it, and there is a copy of the box for every other size.
        let fixed_boxes = {
            use crate::layout::components::FixedBox;
            let tree = &mut *service.tree;
            let written: Vec<_> = std::mem::take(&mut fixed_boxes)
                .into_iter()
                .filter(|(id, ..)| {
                    let above = std::iter::successors(flow.parents[tree.nodes.slot(*id)], |&id| flow.parents[tree.nodes.slot(id)]);
                    !above.into_iter().any(|id| tree.node(id).style.position == taffy::Position::Fixed)
                })
                .collect();
            let corners: Vec<_> = page_contexts.iter().map(|page| geometry.of_page(page).0).collect();
            // `page` is the one that the box is written on, and `copy` whether it is a copy
            let fixed_box = |tree: &UmbruchTree, id: NodeId, page: usize, copy: bool, on: &dyn Fn(usize) -> bool| FixedBox {
                entity: tree.node(id).entity,
                page,
                places: (0..page_contexts.len())
                    .filter(|&other| on(other) && (copy || other != page))
                    .map(|other| (other, corners[other].left - corners[page].left, corners[other].top - corners[page].top))
                    .collect(),
                boxes: tree.nodes_below(id).into_iter().map(|id| tree.node(id).entity).collect(),
            };
            let areas: Vec<umbruch_paginate::PageSpec> = page_contexts.iter().map(|page| geometry.spec(page)).collect();
            let mut sizes: Vec<umbruch_paginate::PageSpec> = vec![];
            areas.iter().for_each(|area| if !sizes.contains(area) { sizes.push(*area) });
            let mut found = vec![];
            // the copies for every size, each with its original and the place of that
            let mut copies: Vec<Vec<(NodeId, usize, Point<f32>)>> = vec![vec![]; sizes.len()];
            for &(id, page, origin) in &written {
                let mut free = fixed_copies.get(&id).into_iter().flatten();
                let mut own = vec![];
                for (size, copies) in sizes.iter().zip(&mut copies) {
                    match (*size != areas[page]).then(|| free.next()).flatten() {
                        Some(&copy) => copies.push((copy, page, origin)),
                        None => own.push(*size),
                    }
                }
                found.push(fixed_box(tree, id, page, false, &|other| own.contains(&areas[other])));
            }
            let nothing = Fragmentainer::whole(window::Window::over(0, 0));
            for (size, copies) in sizes.iter().zip(copies).filter(|(_, copies)| !copies.is_empty()) {
                let page = areas.iter().position(|area| area == size).expect("a page has the size");
                tree.clear_window();
                tree.nodes.replace_children(root, copies.iter().map(|(copy, ..)| *copy));
                let boxes = tree.nodes_below(root);
                tree.clear_caches(&boxes);
                let space = Size { width: AvailableSpace::Definite(size.inline_size), height: AvailableSpace::Definite(size.block_size) };
                tree.layout_root(root, space);
                let corner = &corners[page];
                let location = tree.node(root).layout.location;
                let root_origin = Point { x: corner.left.to_px() + location.x, y: corner.top.to_px() + location.y };
                let bottom = corner.top.to_px() + size.block_size;
                let hoisted = tree.node(root).hoisted.clone();
                let mut writer = writer!(tree, &nothing, page, bottom, 0.0, None);
                for &(copy, home, origin) in &copies {
                    // (where the original would be, for what has no `top` or `left`)
                    let moved = Point {
                        x: origin.x + (corner.left - corners[home].left).to_px(),
                        y: origin.y + (corner.top - corners[home].top).to_px(),
                    };
                    writer.write_fixed_copy(copy, (root, root_origin), Some(moved), None)?;
                }
                // the fixed boxes in the copies
                for &id in hoisted.iter().filter(|id| !copies.iter().any(|(copy, ..)| copy == *id)) {
                    let parent = |id: &NodeId| flow.parents[writer.nodes.slot(*id)];
                    let mut above = std::iter::successors(parent(&id), parent);
                    let copy = above.find(|id| copies.iter().any(|(copy, ..)| copy == id));
                    let block = copy.and_then(|copy| writer.first_boxes.get(&writer.node(copy).entity)).copied();
                    writer.write_fixed_copy(id, (root, root_origin), None, block)?;
                }
                found.extend(copies.iter().map(|&(copy, ..)| fixed_box(tree, copy, page, true, &|other| areas[other] == *size)));
            }
            found
        };
        log::info!("TIMED: layout of the pages {:?}", before.elapsed());
        log::info!(
            "LINES: {} lines, mean badness {:.2}, worst {:.1}, {} over 100",
            line_stats.lines,
            line_stats.badness / line_stats.lines.max(1) as f64,
            line_stats.worst,
            line_stats.loose
        );
        drop(service);
        drop(tree);
        drop(computed_values);
        if !footnote_areas.is_empty() {
            let mut styles = world.write_storage::<ComputedValues>();
            let mut area_boxes = world.write_storage::<crate::layout::components::FootnoteAreaBox>();
            for (entity, style) in footnote_areas {
                styles.insert(entity, style).map_err(|error| error.to_string())?;
                area_boxes.insert(entity, Default::default()).map_err(|error| error.to_string())?;
            }
        }

        // The rules between the columns are boxes with a background of their own.
        {
            let mut rule_storage = world.write_storage::<crate::layout::components::ColumnRule>();
            for rule in rules {
                let entity = rule.entity;
                rule_storage.insert(entity, crate::layout::components::ColumnRule).map_err(|error| error.to_string())?;
                let fragment = LayoutFragment::new(
                    FragmentKind::ColumnRule, Some(rule.owner), rule.parent, rule.position.page,
                ).with_entity(entity, rule.position);
                fragment_tree.push(fragment);
            }
        }

        // Boxes that are on more than one page are split: every page gets the part of the
        // decoration that is on that page.
        let mut fragmented_storage = world.write_storage::<crate::layout::components::Fragmented>();
        let mut fragment_storage = world.write_storage::<crate::layout::components::DecorationFragment>();
        let scopes = world.read_resource::<crate::layout::components::TransformScopes>();
        // (in the order of the entities: a hash map has no order, and the order in which the parts of
        // boxes are painted would change from one run to the next)
        let mut fragments: Vec<_> = fragments.into_iter().collect();
        fragments.sort_by_key(|(entity, _)| entity.id());
        for (entity, parts) in fragments {
            if parts.len() < 2 {
                continue;
            }
            let first = &parts[0];
            let deco = first.decoration;
            let visible = deco.background_color.alpha() > 0
                || deco.has_background_image
                || deco.border.top > PixelLength(0.0)
                || deco.border.bottom > PixelLength(0.0)
                || deco.border.left > PixelLength(0.0)
                || deco.border.right > PixelLength(0.0)
                || parts.iter().any(|part| {
                    part.decoration.border.top > PixelLength(0.0)
                        || part.decoration.border.bottom > PixelLength(0.0)
                });
            // (the parts of a box that clips are where its content is cut off)
            if !visible && scopes.boxes.get(&entity).is_none_or(|scope| scope.clip.is_none()) {
                continue;
            }
            fragmented_storage.insert(entity, crate::layout::components::Fragmented).unwrap();
            let heights: Vec<PixelLength> = parts
                .iter()
                .map(|part| {
                    let deco = &part.decoration;
                    part.position.height + deco.border.top + deco.padding.top + deco.padding.bottom + deco.border.bottom
                })
                .collect();
            let sum = |heights: &[PixelLength]| heights.iter().fold(PixelLength::ZERO, |sum, &height| sum + height);
            let last = parts.iter().rfind(|part| !part.ended).map_or(deco, |part| part.decoration);
            for (index, part) in parts.iter().enumerate() {
                let slice = crate::layout::components::Slice {
                    before: sum(&heights[..index]),
                    after: sum(&heights[index + 1..]),
                    top: (deco.border.top, deco.padding.top),
                    bottom: (last.border.bottom, last.padding.bottom),
                };
                let fragment = entities
                    .build_entity()
                    .with(part.position, &mut positions)
                    .with(part.decoration, &mut decorations)
                    .with(crate::layout::components::DecorationFragment { of: entity, slice: Some(slice) }, &mut fragment_storage)
                    .build();
                fragment_tree.get_mut(part.occurrence).decoration = Some(fragment);
            }
        }
        drop(fragmented_storage);
        drop(fragment_storage);
        drop(scopes);
        drop(text_list_resource);
        drop(extra_paint_flow);
        drop(groups_resource);
        drop(positions);
        drop(decorations);
        drop(page_margins);
        drop(inline_ctxs);
        drop(intrinsic_sizes);
        *world.write_resource::<crate::layout::pages::Pages>() = crate::layout::pages::Pages(page_contexts);
        *world.write_resource::<FragmentTree>() = fragment_tree;
        *world.write_resource::<crate::layout::components::FixedBoxes>() = crate::layout::components::FixedBoxes(fixed_boxes);
        Ok((page_width, repeated_rows))
    }
}

struct Writer<'a, 'w> {
    nodes: &'a LayoutNodes<'w>,
    out_of_flow: &'a [bool],
    entities: &'a Entities<'w>,
    computed_values: &'a ReadStorage<'w, ComputedValues>,
    inline_ctxs: &'a mut WriteStorage<'w, InlineFormattingContext>,
    break_points: &'a crate::layout::inline::BreakPointStore,
    text_runs: &'a ReadStorage<'w, TextRun>,
    aligns: &'a ReadStorage<'w, crate::layout::components::VerticalAlignment>,
    intrinsic_sizes: &'a WriteStorage<'w, IntrinsicSize>,
    line_cache: &'a mut tree::LineCache,
    /// How high the content area of the first page is.
    page_height: f32,
    /// The most lines more or fewer than the best breaking that the paragraphs may have.
    paragraph_variants: u32,
    positions: &'a mut WriteStorage<'w, Position>,
    decorations: &'a mut WriteStorage<'w, Decoration>,
    text_list: &'a mut Vec<BlockLevelElement>,
    extra_paint_flow: &'a mut Vec<crate::layout::components::ExtraPaintEvent>,
    groups: &'a mut Vec<AbsoluteGroup>,
    /// The groups of absolutely positioned and `inline-block` boxes that are being written.
    /// Everything that gets a position while a group is open belongs to it and is not part of
    /// the main flow.
    group_stack: Vec<usize>,
    /// The last entity that was placed in the main flow.
    last_flow_entity: Option<Entity>,
    /// The page that is being written, or the column of it: the part of the document that it has.
    within: &'a Fragmentainer,
    /// How many groups are around it. Its flow is what is written with as many groups open: a column can be
    /// in an `inline-block` box, and a box in a group that was opened in the column is in no flow.
    depth: usize,
    /// The number of the page.
    page: usize,
    /// The bottom of the content area of the page.
    page_bottom: f32,
    /// The parts of the boxes that are on more than one page.
    fragments: &'a mut HashMap<Entity, Vec<Fragment>>,
    fragment_tree: &'a mut FragmentTree,
    first_boxes: &'a mut HashMap<Entity, FragmentId>,
    box_parents: &'a [Option<Entity>],
    flow_parents: &'a [Option<NodeId>],
    box_order: &'a [usize],
    fragment_parent: Option<FragmentId>,
    hoisted: Option<(NodeId, FragmentId)>,
    /// The header rows that the tables repeat, by table: the row group, and what it is written in, which
    /// has all of its items.
    headers: &'a HashMap<NodeId, (NodeId, Fragmentainer)>,
    /// The footer rows that the tables repeat, by table.
    footers: &'a HashMap<NodeId, (NodeId, Fragmentainer)>,
    /// The header or the footer rows of a table that are being written again (one of `repetitions`), as copies of the
    /// boxes.
    repeating: Option<usize>,
    /// The collapsed borders of the cells where the part of the table that is being written starts and ends, and next
    /// to the rows that it repeats.
    cell_edges: collapse::CellEdges,
    /// The rows that have been written again.
    repetitions: &'a mut Vec<crate::layout::copies::Repetition>,
    /// The boxes with `position: fixed`, and the pages that they are written on, with their places there.
    fixed_boxes: &'a mut Vec<(NodeId, usize, Point<f32>)>,
    /// The root, and how far the floats at the top of the page move it down.
    float_shift: (NodeId, f32),
    /// The layouts of the boxes in the column that is being written, which are not the ones the
    /// nodes have (they are the ones of the last column).
    overlay: Option<&'a HashMap<NodeId, columns::Snap>>,
    /// The rules between the columns.
    rules: &'a mut Vec<Rule>,
    /// How well the lines that are written are broken (for the log).
    line_stats: &'a mut LineStats,
    /// What is written of the paragraphs of the page, if the choices of the pages are reported.
    paragraphs_log: Option<&'a mut Vec<serde_json::Value>>,
    /// The cell or the item that is written next, if its row or its line is cut: what the page has of it.
    cut_cell: Option<&'a lanes::LanePart>,
    /// The boxes of the footnote areas, and their styles.
    footnote_areas: &'a mut Vec<(Entity, ComputedValues)>,
    /// The style of the ones of columns.
    column_footnote_area: Option<&'a ComputedValues>,
    statics: statics::StaticPlaces,
    open_heights: &'a mut heights::OpenHeights,
}

/// A rule between two columns: a filled rectangle.
struct Rule {
    /// The entity of the rule, which has its position (in the group of the box it is in, if it is
    /// in one, so that it moves with the group) and its decoration.
    entity: Entity,
    parent: Option<FragmentId>,
    owner: Entity,
    position: Position,
}

impl<'a> Writer<'a, '_> {
    /// The node `id`. The reference does not borrow `self`.
    fn node(&self, id: NodeId) -> &'a Node {
        &self.nodes[id]
    }

    /// The layout of a box: the one in the column that is being written, if there is one.
    fn layout_of(&self, id: NodeId) -> taffy::Layout {
        self.overlay
            .and_then(|overlay| overlay.get(&id))
            .map_or(self.node(id).layout, |snap| snap.layout)
    }

    /// The width and the indent that the lines of a paragraph were broken for.
    fn measured_of(&self, id: NodeId) -> Option<(f32, f32)> {
        match self.overlay.and_then(|overlay| overlay.get(&id)) {
            Some(snap) => snap.measured,
            None => self.node(id).measured,
        }
    }

    /// What the page or the column has of the tables.
    fn cutting(&self) -> fragmentainer::Cutting<'_, '_> {
        fragmentainer::Cutting { nodes: self.nodes, within: self.within, overlay: self.overlay }
    }

    /// The columns of a container, as they were laid out.
    fn columns_of(&self, id: NodeId) -> Option<&'a columns::ColumnLayouts> {
        match self.overlay.and_then(|overlay| overlay.get(&id)) {
            Some(snap) => snap.columns.as_deref(),
            None => self.node(id).columns.as_ref()?.layouts.as_deref(),
        }
    }

    /// The part of a cell or of an item that is cut, as it was laid out.
    fn lane_layout_of(&self, id: NodeId) -> Option<&'a lanes::LaneLayout> {
        match self.overlay.and_then(|overlay| overlay.get(&id)) {
            Some(snap) => snap.lane.as_ref(),
            None => self.node(id).lane_layout(),
        }
    }

    fn shift_of(&self, id: NodeId) -> f32 {
        self.overlay
            .and_then(|overlay| overlay.get(&id))
            .map_or(self.node(id).content_shift, |snap| snap.content_shift)
    }

    fn set_position(&mut self, entity: Entity, x: f32, y: f32, width: f32, height: f32, z: i64) {
        self.set_position_px(entity, PixelLength(x), PixelLength(y), PixelLength(width), PixelLength(height), z);
    }

    fn set_position_px(&mut self, entity: Entity, x: PixelLength, y: PixelLength, width: PixelLength, height: PixelLength, z: i64) {
        if let Some(&group) = self.group_stack.last() {
            let entities = &mut self.groups[group].entities;
            if !entities.contains(&entity) {
                entities.push(entity);
            }
        }
        let _ = self.positions.insert(
            entity,
            Position {
                x,
                y,
                width: width.max(PixelLength::ZERO),
                height: height.max(PixelLength::ZERO),
                z: ZIndex(z),
                page: self.page,
            },
        );
    }

    /// The z index and the z index offset of a child of a box at `z`: a relatively positioned box
    /// starts a layer of its own above the in-flow content.
    fn child_z(&self, child: NodeId, z: i64, z_base: i64) -> (i64, i64) {
        if self.node(child).style.position == taffy::Position::Relative {
            (z_base + REL_Z_STEP + 1, z_base + REL_Z_STEP)
        } else {
            (z + 1, z_base)
        }
    }

    /// The entity that a box is placed with: its own, or the one of its copy if it is written again.
    fn placed(&mut self, entity: Entity) -> Entity {
        match self.repeating {
            Some(repetition) => *self.repetitions[repetition].copies.entry(entity).or_insert_with(|| self.entities.create()),
            None => entity,
        }
    }

    /// The same for a box that is around the rows that are written again, or that is placed already.
    fn placed_around(&self, entity: Entity) -> Entity {
        let around = |repetition: &usize| self.repetitions[*repetition].within;
        std::iter::successors(self.repeating, around)
            .find_map(|repetition| self.repetitions[repetition].copies.get(&entity).copied())
            .unwrap_or(entity)
    }

    /// Whether what is written is in the flow of the page or the column: in no group that was opened in it.
    fn in_flow(&self) -> bool {
        self.group_stack.len() == self.depth
    }

    fn emit(&mut self, element: BlockLevelElement) {
        // absolutely positioned and inline-block boxes are not paginated with the main flow
        if self.group_stack.is_empty() && self.repeating.is_none() {
            self.text_list.push(element);
            self.last_flow_entity = Some(element.entity());
        } else {
            self.extra_paint_flow.push(crate::layout::components::ExtraPaintEvent {
                before: self.text_list.len(), element, repeated: self.repeating, group: self.group_stack.last().copied(),
            });
        }
    }

    fn open_group(&mut self, owner: Option<Entity>) {
        self.groups.push(AbsoluteGroup {
            containing_block: None,
            entities: vec![],
            owner,
            parent: self.group_stack.last().copied(),
            anchor: None,
        });
        self.group_stack.push(self.groups.len() - 1);
    }

    /// Writes the layout of a box and everything in it that is on the page.
    ///   origin       the top left corner of the border box of the box on the page
    ///   parent_flow  the flow that the layout of the box (its size and its edges) is in: the
    ///                one of its parent
    ///   z            the z index of the box
    ///   z_base       the z index offset of the absolutely positioned box the box is in
    fn write_box(
        &mut self,
        id: NodeId,
        origin: Point<f32>,
        parent_flow: Flow,
        z: i64,
        z_base: i64,
    ) -> Result<(), String> {
        let node = self.node(id);
        // (`node.entity` is the box in the document)
        let entity = self.placed(node.entity);
        let layout = self.layout_of(id);
        let content = node.content;
        let in_flow_box = node.span.as_ref().filter(|span| span.anchored.is_none() && self.in_flow());
        // a table row that is cut, or one that is split together with one that is
        let within: &'a Fragmentainer = self.within;
        let cut_row = within.row(id).and_then(|(plan, row)| Some((&**plan, row, row.place?)));
        let (open_start, open_end) = match cut_row {
            Some((_, _, place)) => place.open,
            None => (
                in_flow_box.is_some_and(|span| self.within.window.cut_at_start(id, span)),
                in_flow_box.is_some_and(|span| self.within.window.cut_at_end(id, span)),
            ),
        };
        // A table or a row group is laid out as a whole: the part on the page is cut from it.
        let table_part = node
            .span
            .as_ref()
            .filter(|span| !span.split && !span.kids.is_empty() && content != Content::Inline);
        // A page that goes on inside of a table has the header rows of the table at its top.
        let repeat = if open_start && content == Content::Table { self.repeat_of(id) } else { None };
        let repeat_height = repeat.map_or(0.0, |(_, height)| height);
        // A page that ends inside of a table has the footer rows of the table behind its last row.
        let footer = if open_end && content == Content::Table { self.footer_of(id) } else { None };
        let footer_height = footer.map_or(0.0, |(_, height)| height);
        let (cut_top, cut_height) = match table_part {
            Some(_) => {
                let (top, bottom) = self.cutting().table_fragment(node, layout.size.height);
                // (the layout of a table is already as high as the part of it on the page, with the header rows)
                let height = if content == Content::Table { layout.size.height } else { bottom - top };
                (top, Some(height + footer_height))
            }
            None => (0.0, None),
        };

        // The layout is in the logical axes of the parent: the physical size and edges of the
        // box are found by turning them around if the parent is vertical.
        let (width, mut height) = parent_flow.swap((layout.size.width, layout.size.height));
        if let Some(cut) = cut_height {
            height = cut;
        }
        // a grid or a flex container that is cut, or a cell or an item of one or of table rows
        let own_lane = || within.lines(id).filter(|_| node.is_own_lane()).and_then(|plan| plan.own_lane());
        let lane = self.cut_cell.take().filter(|lane| lane.cell == id).or_else(own_lane);
        let cut_lines = match lane.map(|lane| &lane.content) {
            Some(lanes::LaneContent::Lines(plan)) => Some(&**plan),
            _ => within.lines(id).filter(|_| !node.is_own_lane()).map(|plan| &**plan),
        };
        if let Some(cut) = lane.map(|lane| lane.height).or(cut_row.map(|(.., place)| place.height)).or(cut_lines.map(|plan| plan.height)) {
            height = cut;
        }
        // a box that has a height ends where that does, though its content may go on
        let box_end = match lane {
            Some(lane) if lane.ended => Some(lines::BoxEnd::InFront),
            Some(lane) if !lane.open.1 => Some(lines::BoxEnd::At(lane.height)),
            Some(_) => None,
            None if cut_lines.is_some() => cut_lines.and_then(|plan| plan.box_end),
            None => self.open_end(id, self.page_bottom - origin.y, (open_start, open_end)),
        };
        let has_ended = box_end == Some(lines::BoxEnd::InFront);
        match box_end {
            Some(lines::BoxEnd::InFront) => height = 0.0,
            Some(lines::BoxEnd::At(end)) => height = end,
            Some(lines::BoxEnd::Behind) | None => {}
        }
        // What is painted of a table is the box around its rows, which its captions are outside of. A page
        // that has only captions of the table paints nothing of it.
        let rows_part = node.table.as_ref().map(|table| self.cutting().rows_part(node, table, (open_start, open_end)));
        let captions_only = matches!(rows_part, Some(None));
        let (caption_room, rows_open) = match rows_part {
            Some(Some(part)) => ((part.above, part.below), part.open),
            Some(None) => ((height, 0.0), (true, true)),
            None => ((0.0, 0.0), (open_start, open_end)),
        };
        // (whether the box that is painted goes on at the start and at the end of the page)
        // (a cell goes on where its row does, with its content or without)
        let (cell_start, cell_end) = lane.map_or((false, false), |lane| lane.open);
        let ends_here = matches!(box_end, Some(lines::BoxEnd::At(_)));
        let (goes_on_start, goes_on_end) = (rows_open.0 || cell_start, (rows_open.1 || cell_end) && !ends_here);
        let (open_start, open_end) = (open_start || cell_start, open_end || cell_end);
        let margin = parent_flow.edges_to_physical(layout.margin);
        let mut border = parent_flow.edges_to_physical(layout.border);
        let mut padding = parent_flow.edges_to_physical(layout.padding);
        // (the layout of a table is the one of the whole table, and so are the ones of a cell and of a grid: the part of it has no
        // edge where it is cut)
        let cut_from_whole = table_part.is_some() || lane.is_some() || cut_lines.is_some();
        if cut_from_whole && goes_on_start {
            (border.top, padding.top) = (0.0, 0.0);
        }
        if cut_from_whole && goes_on_end {
            (border.bottom, padding.bottom) = (0.0, 0.0);
        }
        if let Some(edges) = self.edges_at_open_end(id, open_end && ends_here) {
            (padding.bottom, border.bottom) = edges;
        }
        // The logical size and edges of the box itself, which its content is laid out in.
        let flow = node.flow;
        let captions = flow.edges_to_physical(taffy::geometry::Rect {
            left: 0.0,
            right: 0.0,
            top: caption_room.0,
            bottom: caption_room.1,
        });
        let inline_size = flow.swap((width, height));
        let frame = Frame { flow, origin, inline_size: inline_size.0, block_size: inline_size.1 };
        let logical_border = flow.edges_to_logical(border);
        let logical_padding = flow.edges_to_logical(padding);

        let content_x = origin.x + captions.left + border.left + padding.left;
        let content_y = origin.y + captions.top + border.top + padding.top;
        let content_width = width - (captions.left + captions.right) - (border.left + border.right) - (padding.left + padding.right);
        let content_height = height - (captions.top + captions.bottom) - (border.top + border.bottom) - (padding.top + padding.bottom);
        if !open_start {
            self.set_position(entity, content_x, content_y, content_width, content_height.max(0.0), z);
        }

        let mut decoration = self
            .computed_values
            .get(node.entity)
            .map(decoration_colors)
            .unwrap_or_default();
        let edges = |rect: taffy::geometry::Rect<f32>| EdgeValues {
            top: PixelLength(rect.top),
            left: PixelLength(rect.left),
            bottom: PixelLength(rect.bottom),
            right: PixelLength(rect.right),
        };
        decoration.margin = edges(margin);
        decoration.border = edges(border);
        decoration.padding = edges(padding);
        decoration.captions = edges(captions);
        decoration.collapsed = node.collapsed;
        // (at a page break in a table a cell has other neighbours than in the table)
        if let Some(&edges) = self.cell_edges.get(&id) {
            decoration.collapsed = Some(edges);
        }
        // A box that goes on over the page break has no border and padding at the break (they are
        // not in its layout) and no rounded corners there.
        if goes_on_start {
            decoration.radius.top_left = Default::default();
            decoration.radius.top_right = Default::default();
            if let Some(edges) = &mut decoration.collapsed {
                edges.top.paint = false;
                edges.left.extend_start = PixelLength(0.0);
                edges.right.extend_start = PixelLength(0.0);
            }
        }
        if goes_on_end {
            decoration.radius.bottom_left = Default::default();
            decoration.radius.bottom_right = Default::default();
            if let Some(edges) = &mut decoration.collapsed {
                edges.bottom.paint = false;
                edges.left.extend_end = PixelLength(0.0);
                edges.right.extend_end = PixelLength(0.0);
            }
        }
        if captions_only || has_ended {
            decoration = Decoration { margin: decoration.margin, captions: decoration.captions, ..Decoration::default() };
        }
        if !open_start {
            let _ = self.decorations.insert(entity, decoration);
        }
        let fragment_height = if goes_on_end && !captions_only && !has_ended {
            content_height.max(self.page_bottom - content_y)
        } else {
            content_height
        };
        let fragment_position = Position {
            x: PixelLength(content_x),
            y: PixelLength(content_y),
            width: PixelLength(content_width.max(0.0)),
            height: PixelLength(fragment_height.max(0.0)),
            z: ZIndex(z),
            page: self.page,
        };
        let mut fragment = LayoutFragment::new(
            FragmentKind::Box { continuation: open_start, repeated: self.repeating.is_some() },
            Some(entity), self.fragment_parent, self.page,
        );
        fragment.position = Some(fragment_position);
        fragment.box_parent = self.box_parents[self.nodes.slot(id)].map(|parent| self.placed_around(parent));
        fragment.box_order = Some(self.box_order[self.nodes.slot(id)]);
        fragment.containing_block = self.hoisted.filter(|(child, _)| *child == id).map(|(_, block)| block);
        if !open_start {
            fragment.backing = Some(entity);
        }
        let occurrence = self.fragment_tree.push(fragment);
        let fragment_parent = self.fragment_parent.replace(occurrence);
        if !open_start {
            self.first_boxes.entry(entity).or_insert(occurrence);
        }
        if open_start || open_end {
            self.fragments.entry(entity).or_default().push(Fragment {
                occurrence, position: fragment_position, decoration, ended: has_ended,
            });
        }

        if !open_start {
            self.emit(BlockLevelElement::ContainerStart(entity));
        }

        // An orthogonal flow is not split between pages: it is a leaf of the main flow, and its
        // content is placed with it once the page it is on is known.
        let anchored = node.orthogonal && content == Content::Blocks;
        if anchored {
            self.emit(BlockLevelElement::Leaf(entity));
            self.open_group(None);
            if let Some(&group) = self.group_stack.last() {
                self.groups[group].anchor = Some((entity, Point { x: content_x, y: content_y }));
            }
        }

        // the content of a table cell that `vertical-align` moves down (the content of a cell that is cut starts at the top of
        // it, or where the cell in front has left it)
        let shift = match lane.map(|lane| &lane.content) {
            None => self.shift_of(id),
            Some(lanes::LaneContent::LaidOut { shift }) => self.shift_of(id) + shift,
            Some(_) => 0.0,
        };
        let kid_shift = shift - cut_top;
        if lane.is_some() && node.is_own_lane() {
            // (the box is the only item in itself)
            match lane.map(|lane| &lane.content) {
                Some(lanes::LaneContent::Whole) => self.statics.add_whole(id, origin.y),
                _ => self.statics.add_cut(id, false),
            }
        }
        let columns = if node.columns.is_some() { self.columns_of(id) } else { None };
        match content {
            // a grid or a flex container that is cut
            _ if cut_lines.is_some() => {
                self.statics.add_cut(id, !open_start && !node.is_own_lane());
                self.write_items(cut_lines.expect("there is one"), &frame, (z, z_base))?;
            }
            // the columns that the page has of an item
            _ if lane.is_some_and(|lane| matches!(lane.content, lanes::LaneContent::Columns(_))) => {
                let Some(lanes::LaneLayout::Columns(layouts)) = self.lane_layout_of(id) else { unreachable!("the columns are laid out") };
                let sizes = (content_width, content_height);
                self.write_columns(id, layouts, flow, (content_x, content_y), sizes, (z, z_base), (!open_start, !open_end))?;
            }
            // a cell of a table row or an item that is cut: what the page has of its content
            _ if lane.is_some_and(|lane| !matches!(lane.content, lanes::LaneContent::Whole | lanes::LaneContent::LaidOut { .. })) => {
                self.write_lane(id, lane.expect("there is one"), frame, (content_x, content_width), (z, z_base))?;
            }
            Content::Blocks if cut_row.is_some() => {
                let (plan, row, place) = cut_row.expect("there is one");
                self.statics.add_cut(id, false);
                self.write_cells(plan, row, place.y, &frame, (z, z_base))?;
            }
            // a container with columns: the columns are written, one after the other
            _ if columns.is_some() => {
                let layouts = columns.expect("the columns are laid out");
                self.write_columns(
                    id,
                    layouts,
                    flow,
                    (content_x, content_y),
                    (content_width, content_height),
                    (z, z_base),
                    (!open_start, !open_end),
                )?;
            }
            Content::Blocks if table_part.is_some() => {
                // (the rows that are cut are higher than their part of the layout: the boxes
                // behind them are moved down)
                let mut extra = 0.0;
                for &child in &table_part.unwrap().kids {
                    if !self.in_window(child) {
                        continue;
                    }
                    self.write_part(child, &frame, kid_shift + extra, (z, z_base))?;
                    extra += self.cutting().part_extra(child);
                }
            }
            Content::Blocks => {
                for child in self.within.window.children(self.nodes, id) {
                    if self.out_of_flow[self.nodes.slot(child)]
                        || self.node(child).style.display == taffy::Display::None
                    {
                        continue;
                    }
                    let mut child_origin = frame.child_origin(&self.layout_of(child));
                    child_origin.y += shift;
                    let (child_z, child_base) = self.child_z(child, z, z_base);
                    self.write_box(child, child_origin, flow, child_z, child_base)?;
                }
            }
            Content::Inline => {
                // the `inline-block` boxes are written once, with the first part of the paragraph
                if !open_start {
                    self.write_atoms(id, flow, z, z_base)?;
                }
                let content_offset = (
                    logical_border.left + logical_padding.left,
                    logical_border.top + logical_padding.top + shift,
                );
                let content_inline_size = frame.inline_size
                    - (logical_border.left + logical_border.right)
                    - (logical_padding.left + logical_padding.right);
                self.write_lines(id, &frame, content_offset, content_inline_size, z + 1)?;
            }
            Content::Replaced => {
                if self.intrinsic_sizes.get(node.entity).is_some() {
                    self.emit(BlockLevelElement::Leaf(entity));
                }
            }
            Content::Table => {
                // The captions, row groups and rows in document order. The rows and groups
                // contain their cells, which are placed relative to them.
                let parts: Vec<NodeId> = match table_part {
                    Some(span) => span.kids.iter().copied().filter(|&kid| self.in_window(kid)).collect(),
                    None => node.table.iter().flat_map(|table| table.boxes.iter().copied()).collect(),
                };
                // The footer is directly behind the last row, and what is left of the page is below
                // it. A row that is split has all the height that is left, so the footer behind it is
                // at the bottom of the page (CSS Tables 3, 6.1). The page has no room for the
                // `border-spacing` in front of the footer: it is as much of it as there is.
                let bottom_before = self.page_bottom;
                let last_bottom = frame.origin.y + shift + (inline_size.1 - footer_height);
                let lowest = last_bottom.max(bottom_before - footer_height);
                let row_is_split = self.within.window.end_container.is_some_and(|id| self.within.row(id).is_none_or(|(plan, _)| plan.fills));
                let spacing = node.style.gap.height.into_raw().value().max(0.0);
                let footer_top = if row_is_split { lowest } else { lowest.min(last_bottom + spacing) };
                let edges = self.edges_at_breaks(id, if captions_only { (false, false) } else { (goes_on_start, goes_on_end) });
                let edges_before = std::mem::replace(&mut self.cell_edges, edges);
                if let Some((header, _)) = repeat {
                    // the header rows again, at the top of the part of the table on this page
                    let header_layout = self.layout_of(header);
                    let mut header_origin = frame.child_origin(&header_layout);
                    header_origin.y += shift - header_layout.location.y;
                    let (header_z, header_base) = self.child_z(header, z, z_base);
                    let headers = self.headers;
                    self.write_again(header, &headers[&id].1, header_origin, flow, (header_z, header_base))?;
                }
                if footer.is_some() {
                    self.page_bottom = if row_is_split { footer_top } else { last_bottom };
                }
                let mut extra = 0.0;
                for child in parts {
                    self.write_part(child, &frame, kid_shift + repeat_height + extra, (z, z_base))?;
                    extra += self.cutting().part_extra(child);
                }
                self.page_bottom = bottom_before;
                if let Some((footer, _)) = footer {
                    // the footer rows again, directly behind the last row of the part of the table
                    // on this page
                    let footer_layout = self.layout_of(footer);
                    let mut footer_origin = frame.child_origin(&footer_layout);
                    footer_origin.y = footer_top;
                    let (footer_z, footer_base) = self.child_z(footer, z, z_base);
                    let footers = self.footers;
                    self.write_again(footer, &footers[&id].1, footer_origin, flow, (footer_z, footer_base))?;
                }
                self.cell_edges = edges_before;
            }
        }

        if anchored {
            self.group_stack.pop();
        }
        if !open_end {
            self.emit(BlockLevelElement::ContainerEnd(entity));
        }

        // the absolutely positioned boxes this box is the containing block of (the ones of a grid
        // that is split over pages are written with its first part)
        let continued = open_start && lane.is_none() && cut_lines.is_some();
        let whole_height = parent_flow.swap((layout.size.width, layout.size.height)).1;
        for &child in self.hoisted_of(id) {
            let child_layout = self.layout_of(child);
            let mut child_origin = frame.child_origin(&child_layout);
            let Some(static_top) = self.take_static(child, id, frame.origin.y, child_layout.location.y) else { continue };
            // (one that is in an item of the grid is where that is)
            let moved = !frame.flow.is_vertical() && (static_top - child_origin.y).abs() > 0.01;
            if moved {
                child_origin.y = static_top;
            } else if continued {
                continue;
            }
            // (a fixed box is in the content area of the page, and the root is below the floats at the top of it)
            let style = &self.node(child).style;
            let (root, float_shift) = self.float_shift;
            if id == root && style.position == taffy::Position::Fixed && !(style.inset.top.is_auto() && style.inset.bottom.is_auto()) {
                child_origin.y -= float_shift;
            }
            // (where one is that has a `bottom`, if the box is not as high as it was laid out)
            let from_bottom = || {
                let offset = style.inset.bottom.resolve_or_zero(Some(height - border.top - border.bottom), tree::calc);
                origin.y + height - border.bottom - offset - child_layout.margin.bottom - child_layout.size.height
            };
            let at_bottom = style.inset.top.is_auto() && !style.inset.bottom.is_auto() && !frame.flow.is_vertical();
            if at_bottom && ends_here && lane.is_none() && cut_lines.is_none() {
                // (an open box ends above its content)
                child_origin.y = from_bottom();
            }
            // The boxes that a cell is the containing block of are in its first part, or in its last one if they are
            // placed from the bottom. What has no place of its own is where the text that it is in is.
            if let Some(lane) = lane {
                let inset = &self.node(child).style.inset;
                // (a box with a least height can be higher than in the layout as a whole: the room that a page leaves is in it)
                let grows = node.is_own_lane() && self.node(id).style.size.height.is_auto();
                let on_page = match (inset.top.is_auto(), inset.bottom.is_auto()) {
                    (true, false) if grows => {
                        child_origin.y = from_bottom();
                        ends_here
                    }
                    // (the parts of a box with a height are together what it is as a whole: a box is in the one that has
                    // its bottom, unless it is too high to go there)
                    (false, _) | (_, false) if node.is_own_lane() => {
                        let (top, height) = (child_origin.y - frame.origin.y, self.layout_of(child).size.height);
                        let place = if height <= self.page_height / 2.0 { top + height } else { top + 1.0 };
                        child_origin.y -= lane.passed;
                        if lane.open.0 {
                            child_origin.y = child_origin.y.max(frame.origin.y);
                        }
                        (place > lane.passed || !lane.open.0) && (place <= lane.passed + lane.height || !lane.open.1)
                    }
                    (false, _) => !lane.open.0,
                    (true, false) => {
                        child_origin.y += lane.height - whole_height;
                        !lane.open.1
                    }
                    _ if matches!(lane.content, lanes::LaneContent::Lines(_)) => moved || lane.starts,
                    _ => matches!(lane.content, lanes::LaneContent::Whole | lanes::LaneContent::LaidOut { .. }),
                };
                if !on_page {
                    continue;
                }
            }
            self.write_hoisted(child, child_origin, flow, z_base, occurrence)?;
        }
        self.fragment_parent = fragment_parent;
        Ok(())
    }

    /// Writes the header or the footer rows of a table on another page or in another column than their own, as a copy. `within`
    /// has all of the items of the rows.
    fn write_again(&mut self, rows: NodeId, within: &'a Fragmentainer, origin: Point<f32>, flow: Flow, (z, z_base): (i64, i64)) -> Result<(), String> {
        self.repetitions.push(crate::layout::copies::Repetition {
            rows: self.node(rows).entity,
            within: self.repeating,
            copies: Default::default(),
        });
        let repeating_before = self.repeating.replace(self.repetitions.len() - 1);
        let within_before = std::mem::replace(&mut self.within, within);
        let written = self.write_box(rows, origin, flow, z, z_base);
        self.within = within_before;
        self.repeating = repeating_before;
        written
    }

    /// Writes a box of a table or of a row group: a caption, a row group or a row. `frame` is the part of the table or of the group, and
    /// `shift` how much further down the boxes in it are than its layout has them.
    fn write_part(&mut self, id: NodeId, frame: &Frame, shift: f32, (z, z_base): (i64, i64)) -> Result<(), String> {
        let mut origin = frame.child_origin(&self.layout_of(id));
        origin.y += shift + self.part_top(id) + self.cutting().row_shift(id);
        let (child_z, child_base) = self.child_z(id, z, z_base);
        let within: &'a Fragmentainer = self.within;
        let Some((plan, row)) = within.row(id) else {
            // (what is in the header of a table is on the page of the table's own header only)
            if self.repeating.is_none() {
                self.statics.add_whole(id, origin.y);
            }
            return self.write_box(id, origin, frame.flow, child_z, child_base);
        };
        // (the box of a cell that spans rows, and has nothing on the next page, ends with the last row on this one)
        let bottom = origin.y - row.place.map_or(0.0, |place| place.y) + plan.height;
        let bottom_before = self.page_bottom;
        if !plan.fills {
            self.page_bottom = bottom_before.min(bottom);
        }
        let written = if row.place.is_some() {
            self.write_box(id, origin, frame.flow, child_z, child_base)
        } else {
            // (the row has ended on a page in front, but not all of the cells that start in it)
            self.statics.add_cut(id, false);
            let size = self.layout_of(id).size;
            let frame = Frame { flow: frame.flow, origin, inline_size: size.width, block_size: 0.0 };
            self.write_cells(plan, row, 0.0, &frame, (child_z, child_base))
        };
        self.page_bottom = bottom_before;
        written
    }

    /// Writes what the page has of the cells that start in a row. `y` is the top of the row in the part of the rows that are split
    /// together, and `frame` the part of the row.
    fn write_cells(&mut self, plan: &'a rows::RowsPlan, row: &rows::RowPart, y: f32, frame: &Frame, (z, z_base): (i64, i64)) -> Result<(), String> {
        for lane in plan.lanes_of(row) {
            let mut origin = frame.child_origin(&self.layout_of(lane.cell));
            origin.y += lane.y - y;
            let (child_z, child_base) = self.child_z(lane.cell, z, z_base);
            if matches!(lane.content, lanes::LaneContent::Whole | lanes::LaneContent::LaidOut { .. }) {
                self.statics.add_whole(lane.cell, origin.y);
            }
            self.cut_cell = Some(lane);
            self.write_box(lane.cell, origin, frame.flow, child_z, child_base)?;
        }
        Ok(())
    }

    /// The out-of-flow boxes that a box is the containing block of.
    fn hoisted_of(&self, id: NodeId) -> &'a [NodeId] {
        self.overlay.and_then(|overlay| overlay.get(&id)).map_or(&self.node(id).hoisted, |snap| &snap.hoisted)
    }

    /// Writes an out-of-flow box, with `block` as the fragment of its containing block.
    fn write_hoisted(&mut self, id: NodeId, origin: Point<f32>, flow: Flow, z_base: i64, block: FragmentId) -> Result<(), String> {
        self.open_group(None);
        let abs_base = z_base + ABS_Z_STEP;
        if self.node(id).style.position == taffy::Position::Fixed && self.repeating.is_none() {
            self.fixed_boxes.push((id, self.page, origin));
        }
        let hoisted_before = self.hoisted.replace((id, block));
        self.write_box(id, origin, flow, abs_base + 1, abs_base)?;
        self.hoisted = hoisted_before;
        self.group_stack.pop();
        Ok(())
    }

    /// Writes a box of a copy of a fixed box: the copy or a fixed box in it, which `root` was laid out with.
    /// `static_origin` is the place of the copy on the axes on which it has no insets. `block` is the fragment of the copy
    /// for a box in it.
    fn write_fixed_copy(
        &mut self,
        id: NodeId,
        (root, root_origin): (NodeId, Point<f32>),
        static_origin: Option<Point<f32>>,
        block: Option<FragmentId>,
    ) -> Result<(), String> {
        let flow = self.node(root).flow;
        let size = self.node(root).layout.size;
        let (inline_size, block_size) = flow.swap((size.width, size.height));
        let frame = Frame { flow, origin: root_origin, inline_size, block_size };
        let mut origin = frame.child_origin(&self.layout_of(id));
        if let Some(static_origin) = static_origin {
            let inset = &self.node(id).style.inset;
            let is_static = (inset.left.is_auto() && inset.right.is_auto(), inset.top.is_auto() && inset.bottom.is_auto());
            let (static_x, static_y) = if flow.is_vertical() { (is_static.1, is_static.0) } else { is_static };
            if static_x {
                origin.x = static_origin.x;
            }
            if static_y {
                origin.y = static_origin.y;
            }
        }
        self.open_group(None);
        let hoisted_before = std::mem::replace(&mut self.hoisted, block.map(|block| (id, block)));
        self.write_box(id, origin, flow, ABS_Z_STEP + 1, ABS_Z_STEP)?;
        self.hoisted = hoisted_before;
        self.group_stack.pop();
        Ok(())
    }

    /// Writes what the page has of the items of a grid or a flex container that is cut. `frame` is the part of the container.
    fn write_items(&mut self, plan: &'a lines::LinesPlan, frame: &Frame, (z, z_base): (i64, i64)) -> Result<(), String> {
        for item in plan.items() {
            let id = match item {
                lines::ItemPart::Whole { node, .. } => *node,
                lines::ItemPart::Lane(lane) => lane.cell,
            };
            let mut origin = frame.child_origin(&self.layout_of(id));
            let (child_z, child_base) = self.child_z(id, z, z_base);
            let lane = match item {
                lines::ItemPart::Whole { shift, .. } => {
                    origin.y += shift;
                    self.statics.add_whole(id, origin.y);
                    self.write_box(id, origin, frame.flow, child_z, child_base)?;
                    continue;
                }
                lines::ItemPart::Lane(lane) => lane,
            };
            origin.y = frame.origin.y + lane.y;
            let is_table = self.node(id).content == Content::Table;
            match (&lane.content, self.lane_layout_of(id)) {
                // (a table is in its own flow, so it is split as one that is no item is)
                (lanes::LaneContent::Cut(_), Some(lanes::LaneLayout::Columns(layouts))) if is_table => {
                    let bottom = self.page_bottom;
                    self.write_in_column(&layouts.plan.columns[0], &layouts.columns[0], bottom, |writer| {
                        writer.write_box(id, origin, frame.flow, child_z, child_base)?;
                        writer.add_statics(id, origin.y, &layouts.unplaced);
                        Ok(())
                    })?;
                }
                (lanes::LaneContent::Nothing, _) if is_table => {}
                (lanes::LaneContent::Whole | lanes::LaneContent::Lines(_), Some(lanes::LaneLayout::Boxes(boxes))) => {
                    if matches!(lane.content, lanes::LaneContent::Whole) {
                        self.statics.add_whole(id, origin.y);
                    }
                    let overlay_before = self.overlay.replace(boxes);
                    self.cut_cell = Some(lane);
                    let written = self.write_box(id, origin, frame.flow, child_z, child_base);
                    self.overlay = overlay_before;
                    written?;
                }
                _ => {
                    self.cut_cell = Some(lane);
                    self.write_box(id, origin, frame.flow, child_z, child_base)?;
                }
            }
        }
        Ok(())
    }

    /// Writes what the page has of the content of a cell or an item that is cut. `frame` is the part of the cell on the page.
    fn write_lane(
        &mut self,
        id: NodeId,
        lane: &'a lanes::LanePart,
        frame: Frame,
        (content_x, content_width): (f32, f32),
        (z, z_base): (i64, i64),
    ) -> Result<(), String> {
        if !matches!(lane.content, lanes::LaneContent::Cut(_)) {
            return Ok(());
        }
        let Some(lanes::LaneLayout::Columns(layouts)) = self.lane_layout_of(id) else { unreachable!("the part of the cell is laid out") };
        if self.node(id).content == Content::Inline && lane.starts {
            self.write_atoms(id, frame.flow, z, z_base)?;
        }
        let block = self.fragment_parent.expect("the cell has a fragment");
        // (a box in the cell that goes on on the next page is painted down to the end of this one, as the cell is)
        let bottom = self.page_bottom;
        self.write_in_column(&layouts.plan.columns[0], &layouts.columns[0], bottom, |writer| {
            writer.write_flow(id, &frame, (content_x - frame.origin.x, lane.top), content_width, (z, z_base))?;
            for &child in writer.hoisted_of(id) {
                let inset = &writer.node(child).style.inset;
                if inset.top.is_auto() && inset.bottom.is_auto() {
                    let layout = writer.layout_of(child);
                    let mut origin = frame.child_origin(&layout);
                    let Some(top) = writer.take_static(child, id, frame.origin.y, layout.location.y) else { continue };
                    if !frame.flow.is_vertical() {
                        origin.y = top;
                    }
                    writer.write_hoisted(child, origin, frame.flow, z_base, block)?;
                }
            }
            writer.add_statics(id, frame.origin.y, &layouts.unplaced);
            Ok(())
        })
    }

    /// Writes something that is in a column, with the layouts that the boxes have there. `bottom` is where the text of the
    /// column ends: the part of a box that goes on in the next column is painted down to it.
    fn write_in_column(
        &mut self,
        column: &'a Fragmentainer,
        snapshot: &'a HashMap<NodeId, columns::Snap>,
        bottom: f32,
        write: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let within_before = std::mem::replace(&mut self.within, column);
        let depth_before = std::mem::replace(&mut self.depth, self.group_stack.len());
        let overlay_before = self.overlay.replace(snapshot);
        let bottom_before = std::mem::replace(&mut self.page_bottom, bottom);
        let written = write(self);
        self.within = within_before;
        self.depth = depth_before;
        self.overlay = overlay_before;
        self.page_bottom = bottom_before;
        written
    }

    /// Writes the content of a box that a column (`frame`) has a part of: its lines, `width` wide, or its blocks.
    fn write_flow(&mut self, id: NodeId, frame: &Frame, content_offset: (f32, f32), width: f32, (z, z_base): (i64, i64)) -> Result<(), String> {
        if self.node(id).content == Content::Inline {
            return self.write_lines(id, frame, content_offset, width, z + 1);
        }
        for child in self.within.window.children(self.nodes, id) {
            if self.out_of_flow[self.nodes.slot(child)] || self.node(child).style.display == taffy::Display::None {
                continue;
            }
            let child_origin = frame.child_origin(&self.layout_of(child));
            let (child_z, child_base) = self.child_z(child, z, z_base);
            self.write_box(child, child_origin, frame.flow, child_z, child_base)?;
        }
        Ok(())
    }

    /// Writes the `inline-block` boxes of the lines of a box.
    fn write_atoms(&mut self, id: NodeId, flow: Flow, z: i64, z_base: i64) -> Result<(), String> {
        for &atom in &self.node(id).atoms {
            // The contents of an `inline-block` box are placed relative to the top left corner of
            // its margin box. They are moved to the line the box is on later.
            let owner = self.placed(self.node(atom).entity);
            self.open_group(Some(owner));
            // the border box is inside of the margin box, which is placed on the line
            let margin = flow.edges_to_physical(self.node(atom).layout.margin);
            let location = Point { x: margin.left, y: margin.top };
            let (atom_z, atom_base) = self.child_z(atom, z, z_base);
            self.write_box(atom, location, flow, atom_z, atom_base)?;
            self.group_stack.pop();
        }
        Ok(())
    }

    /// Starts the box around some footnotes that are `height` high together. `origin` is the top left corner of its margin box,
    /// and the one of its content box then.
    fn open_footnote_area(&mut self, style: &ComputedValues, area: &paginate::FootnoteBox, origin: &mut Point<f32>, height: f32, z: i64) -> Entity {
        let (x, y) = area.content_offset();
        (origin.x, origin.y) = (origin.x + x, origin.y + y);
        let entity = self.entities.create();
        self.set_position(entity, origin.x, origin.y, area.measure.inline_size, height, z);
        let _ = self.decorations.insert(entity, area.decoration);
        let position = *self.positions.get(entity).expect("the area has a position");
        let fragment = LayoutFragment::new(FragmentKind::FootnoteArea, Some(entity), self.fragment_parent, self.page);
        self.fragment_parent = Some(self.fragment_tree.push(fragment.with_entity(entity, position)));
        self.emit(BlockLevelElement::ContainerStart(entity));
        self.footnote_areas.push((entity, style.clone()));
        entity
    }

    /// Writes the footnotes of a column of a container, from the top left corner of the area that they are in on.
    fn write_column_notes(&mut self, layouts: &'a columns::ColumnLayouts, column: usize, mut origin: Point<f32>, (z, z_base): (i64, i64)) -> Result<(), String> {
        let (parts, notes) = (&layouts.plan.notes[column], &layouts.notes[column]);
        let height: f32 = notes.iter().map(|(note, _)| note.outer_height()).sum();
        let area = layouts.plan.note_area.as_ref().zip(self.column_footnote_area);
        let entity = area.map(|(area, style)| self.open_footnote_area(style, area, &mut origin, height, z));
        for ((id, part), (note, snaps)) in parts.iter().zip(notes) {
            let place = Point { x: origin.x + note.margin.left, y: origin.y + note.margin.top };
            // (a note is painted as far as it goes)
            self.write_in_column(part, snaps, place.y, |writer| writer.write_box(*id, place, Flow::HorizontalTb, z, z_base))?;
            origin.y += note.outer_height();
        }
        if let Some(entity) = entity {
            self.emit(BlockLevelElement::ContainerEnd(entity));
        }
        Ok(())
    }

    /// Writes the columns of a container: what is in every column of it, where the column is,
    /// and the rules between the columns.
    #[allow(clippy::too_many_arguments)]
    fn write_columns(
        &mut self,
        id: NodeId,
        layouts: &'a columns::ColumnLayouts,
        flow: Flow,
        (content_x, content_y): (f32, f32),
        (content_width, content_height): (f32, f32),
        (z, z_base): (i64, i64),
        (first_fragment, last_fragment): (bool, bool),
    ) -> Result<(), String> {
        let node = self.node(id);
        let plan = &layouts.plan;
        // The columns of a container that goes on fill the page (https://drafts.csswg.org/css-break-4/#box-splitting), and their
        // footnotes are at the bottom of it. (Columns that go on have one line.)
        let stretched = if !last_fragment {
            (self.page_bottom - content_y - plan.height).max(0.0)
        } else {
            0.0
        };
        let content_height = content_height + stretched;
        // (the `inline-block` boxes are written once, with the first fragment of the container)
        if node.content == Content::Inline && first_fragment {
            self.write_atoms(id, flow, z, z_base)?;
        }
        // the first column of a container with a direction from right to left is at the right
        let rtl = node.mirror_rtl;
        // (the place of a column in its line)
        let column_x = |index: usize| {
            if rtl {
                content_x + content_width - (index + 1) as f32 * plan.width - index as f32 * plan.gap
            } else {
                content_x + index as f32 * (plan.width + plan.gap)
            }
        };
        // The lines of columns and the spanners between them are written from the top, so that the
        // order of the content is the order of reading.
        let mut spanners = plan.spanners.iter().zip(&layouts.spanners).peekable();
        for (index, (column, snapshot)) in plan.columns.iter().zip(&layouts.columns).enumerate() {
            let (row, in_row) = plan.row_of(index);
            while let Some((place, snaps)) = spanners.next_if(|(place, _)| place.columns_before <= index) {
                self.write_spanner(layouts, place, snaps, flow, (content_x, content_y), z, z_base)?;
            }
            let has_notes = !plan.notes[index].is_empty();
            // (the notes that have no room are below the text, too)
            let row_height = if has_notes { (row.height + stretched).max(plan.used[index]) } else { row.height + stretched };
            let row_top = content_y + row.top;
            let source = self.placed_around(node.entity);
            let occurrence = self.fragment_tree.push(LayoutFragment::new(
                FragmentKind::Column(index), Some(source), self.fragment_parent, self.page,
            ));
            let fragment_parent = self.fragment_parent.replace(occurrence);

            // The floats of the column are at its top and its bottom, and its text is between
            // them (the column is as high as the fragment, which has them).
            let floats = &layouts.floats[index];
            let height_of = |side| -> f32 {
                floats.iter().filter(|placed| placed.side == side).map(|placed| placed.outer).sum()
            };
            let (top_floats, bottom_floats) =
                (height_of(umbruch_paginate::FloatSide::Top), height_of(umbruch_paginate::FloatSide::Bottom));
            let overhead = plan.note_area.as_ref().filter(|_| has_notes).map_or(0.0, |area| area.measure.overhead);
            let notes = layouts.notes[index].iter().map(|(note, _)| note.outer_height()).sum::<f32>() + overhead;
            let bottom = row_top + row_height - bottom_floats - notes;
            let frame = Frame {
                flow,
                origin: Point { x: column_x(in_row), y: row_top + top_floats },
                inline_size: plan.width,
                block_size: row_height - top_floats - bottom_floats - notes,
            };
            // (balanced columns can be less high than the container, and the boxes that go on in the next one end there)
            let cut = bottom - (row.height - row.cut);
            let written = self.write_in_column(column, snapshot, cut, |writer| {
                for (side, mut y) in [(umbruch_paginate::FloatSide::Top, row_top), (umbruch_paginate::FloatSide::Bottom, bottom)] {
                    for placed in floats.iter().filter(|placed| placed.side == side) {
                        let origin = Point { x: column_x(in_row) + placed.margin.left, y: y + placed.margin.top };
                        writer.write_box(placed.id, origin, flow, z + 1, z_base)?;
                        y += placed.outer;
                    }
                }
                writer.write_flow(id, &frame, (0.0, 0.0), plan.width, (z, z_base))
            });
            let written = written.and_then(|()| match has_notes {
                true => self.write_column_notes(layouts, index, Point { x: column_x(in_row), y: bottom + bottom_floats }, (z + 1, z_base)),
                false => Ok(()),
            });
            self.fragment_parent = fragment_parent;
            written?;
        }
        for (place, snaps) in spanners {
            self.write_spanner(layouts, place, snaps, flow, (content_x, content_y), z, z_base)?;
        }

        // the rules are in the middle of the gaps between two columns that have content, in every
        // line of columns
        let Some(style) = self.computed_values.get(node.entity) else {
            return Ok(());
        };
        let width = style.layout.column_rule_width.to_px();
        if !style.layout.column_rule_style.is_visible() || width <= 0.0 {
            return Ok(());
        }
        use crate::style::properties::computed::{Color, color_to_paint};
        let color = match style.layout.column_rule_color {
            Color::CurrentColor => color_to_paint(style.appearance.color),
            color => color_to_paint(color),
        };
        for index in 1..plan.columns.len() {
            let (row, in_row) = plan.row_of(index);
            if in_row == 0 {
                continue;
            }
            let (before, after) = (column_x(in_row - 1), column_x(in_row));
            // the gap is between the end of the one that is on the left and the start of the other
            let (left, right) = if rtl { (after + plan.width, before) } else { (before + plan.width, after) };
            // (the rule is written like a box: in an `inline-block` or an absolutely positioned
            // box, it is in the group of the box and moves with it)
            let entity = self.entities.create();
            let height = if plan.spanners.is_empty() { content_height } else { row.height + stretched }.max(0.0);
            self.set_position(entity, (left + right) / 2.0 - width / 2.0, content_y + row.top, width, height, z + 1);
            let _ = self.decorations.insert(entity, Decoration { background_color: color, ..Decoration::default() });
            let position = *self.positions.get(entity).expect("the rule has a position");
            self.rules.push(Rule { entity, parent: self.fragment_parent, owner: self.placed_around(node.entity), position });
        }
        Ok(())
    }

    /// Writes a spanner of a container with columns, with the layouts of its boxes for the width of
    /// the container (`content_x`, `content_y`: the top left corner of its content box).
    #[allow(clippy::too_many_arguments)]
    fn write_spanner(
        &mut self,
        layouts: &'a columns::ColumnLayouts,
        place: &columns::SpannerPlace,
        snaps: &'a HashMap<NodeId, columns::Snap>,
        flow: Flow,
        (content_x, content_y): (f32, f32),
        z: i64,
        z_base: i64,
    ) -> Result<(), String> {
        // the spanner is laid out whole: no window cuts it
        let within_before = std::mem::replace(&mut self.within, &layouts.whole);
        let depth_before = std::mem::replace(&mut self.depth, self.group_stack.len());
        let overlay_before = self.overlay.replace(snaps);
        let origin = Point { x: content_x + place.margin_left, y: content_y + place.top };
        let (child_z, child_base) = self.child_z(place.node, z, z_base);
        let written = self.write_box(place.node, origin, flow, child_z, child_base);
        self.within = within_before;
        self.depth = depth_before;
        self.overlay = overlay_before;
        written
    }

    /// The header rows that the page repeats at the top of a table that it goes on in, and their
    /// height: the page starts behind the header (and behind the break that follows it), and the
    /// header is not more than a quarter of the page.
    fn repeat_of(&self, table: NodeId) -> Option<(NodeId, f32)> {
        let (header, _) = self.headers.get(&table)?;
        let span = self.node(*header).span.as_ref()?;
        let height = self.layout_of(*header).size.height;
        // (not more than a quarter of the page, as the kernel has it)
        let window = &self.within.window;
        let behind = window.is_behind(span) && self.node(table).table.as_ref().is_some_and(|table| table.has_rows_in(window));
        (behind && self.within.repeats(height)).then(|| (*header, height))
    }

    /// The collapsed borders of the cells where the part of a table on the page starts and ends (`open`: whether the
    /// table goes on there), and next to the header and footer rows that are repeated.
    fn edges_at_breaks(&self, table: NodeId, open: (bool, bool)) -> collapse::CellEdges {
        let mut found = HashMap::default();
        let Some(structure) = self.node(table).table.as_ref().filter(|_| open.0 || open.1) else {
            return found;
        };
        let Some((cells, columns)) = structure.collapsed() else {
            return found;
        };
        let rtl = self
            .computed_values
            .get(self.node(table).entity)
            .is_some_and(|style| style.text.direction == crate::style::properties::specified::Direction::Rtl);
        // the first or the last row of the table or of a row group, of the ones that the page has if it is asked for (then a
        // row that is cut there is none)
        let row_in = |id: NodeId, last: bool, on_page: bool| {
            let kid_of = |id: NodeId| {
                let mut kids = self.node(id).span.as_ref()?.kids.iter().copied().filter(|&kid| !on_page || self.in_window(kid));
                if last { kids.next_back() } else { kids.next() }
            };
            let row = kid_of(id).map(|kid| kid_of(kid).unwrap_or(kid))?;
            match self.within.row(row).filter(|_| on_page) {
                None => Some(row),
                Some((plan, _)) if last => plan.last_row().filter(|(_, place)| !place.open.1).map(|(row, _)| row),
                Some((plan, _)) => plan.first_row().filter(|(_, place)| !place.open.0).map(|(row, _)| row),
            }
        };
        let (first, last) = (row_in(table, false, true), row_in(table, true, true));
        let header = self.repeat_of(table).and_then(|(header, _)| row_in(header, true, false));
        let footer = self.footer_of(table).and_then(|(footer, _)| row_in(footer, false, false));
        let mut resolve = |above: Option<NodeId>, below: Option<NodeId>| {
            let above = above.and_then(|row| structure.junction_row(row, true));
            let below = below.and_then(|row| structure.junction_row(row, false));
            collapse::Junction { above, below }.resolve(self.nodes, self.computed_values, (cells, columns, rtl), &mut found);
        };
        if open.0 {
            resolve(header, first);
        }
        if open.1 {
            // (the last row can end above the bottom of the page, next to a cell that spans rows and goes on: the footer is not
            // directly behind it then)
            if footer.is_some() && last.and_then(|row| self.within.row(row)).is_some_and(|(plan, _)| plan.fills) {
                resolve(last, None);
                resolve(None, footer);
            } else {
                resolve(last, footer);
            }
        }
        found
    }

    /// The footer rows that the page repeats behind the last row of a table that it ends in, and
    /// their height: the footer is not on the page, and it is not more than a quarter of it (CSS
    /// Tables 3, 6.2).
    fn footer_of(&self, table: NodeId) -> Option<(NodeId, f32)> {
        let (footer, _) = self.footers.get(&table)?;
        let span = self.node(*footer).span.as_ref()?;
        let height = self.layout_of(*footer).size.height;
        let window = &self.within.window;
        let in_front = window.is_in_front_of(span) && self.node(table).table.as_ref().is_some_and(|table| table.has_rows_in(window));
        (in_front && self.within.repeats(height)).then(|| (*footer, height))
    }

    /// How far the top of the part of a row group that is on the page is below its top.
    fn part_top(&self, id: NodeId) -> f32 {
        let node = self.node(id);
        if node.span.as_ref().is_some_and(|span| !span.split && !span.kids.is_empty()) {
            self.cutting().table_fragment(node, self.layout_of(id).size.height).0
        } else {
            0.0
        }
    }

    /// Whether a box of the flow has items on the page.
    fn in_window(&self, id: NodeId) -> bool {
        self.node(id)
            .span
            .as_ref()
            .is_some_and(|span| self.within.window.has(span))
    }

    /// Places the lines of the inline content of a box that are on the page. The lines are laid
    /// out in the logical axes of `frame`: `content_offset` is the position of the content box
    /// relative to the border box and `width` its inline size.
    fn write_lines(
        &mut self,
        id: NodeId,
        frame: &Frame,
        content_offset: (f32, f32),
        width: f32,
        z: i64,
    ) -> Result<(), String> {
        let entity = self.node(id).entity;
        let style = self.computed_values.get(entity);
        let indent = style
            .map(|s| s.text.text_indent.amount.absolute(PixelLength(width)).to_px())
            .unwrap_or(0.0);
        // what the measure function of Taffy broke the lines for
        let (line_width, indent) = self.measured_of(id).unwrap_or((width, indent));
        let cut = self.within.window.cut_of(id);
        // the shape that the lines were broken for (the paragraph may have been laid out since)
        let shape = self.overlay.and_then(|overlay| overlay.get(&id)).map_or(&self.node(id).shape, |snap| &snap.shape).clone();
        // (the paragraph of a copy has the lines of the copy)
        let placed = self.placed(entity);
        if placed != entity && !self.inline_ctxs.contains(placed) {
            if let Some(copy) = self.inline_ctxs.get(entity).map(InlineFormattingContext::without_lines) {
                let _ = self.inline_ctxs.insert(placed, copy);
            }
        }
        let Some(ifc) = self.inline_ctxs.get_mut(placed) else {
            return Ok(());
        };
        ifc.shape = shape;
        let ifc = ifc.view(self.break_points);
        let looseness = style.map_or(0, |style| style.page.looseness as u32);
        let way = self.within.variants.get(&id).copied().unwrap_or(0);
        let variant = (way, self.paragraph_variants.min(looseness));
        let measured = lines_between(
            self.line_cache,
            ifc,
            entity.id(),
            cut,
            variant,
            PixelLength(line_width),
            PixelLength(indent),
            self.text_runs,
            self.intrinsic_sizes,
            self.aligns,
        );
        for line in &measured {
            self.line_stats.add(line.badness);
        }
        if self.paragraphs_log.is_some() {
            let ways = if variant.1 > 0 {
                let from = cut.and_then(|(from, _)| from).map(tree::LineCut::of);
                tree::variants_from(
                    self.line_cache,
                    ifc,
                    entity.id(),
                    from,
                    PixelLength(line_width),
                    PixelLength(indent),
                    variant.1,
                    self.text_runs,
                    self.intrinsic_sizes,
                    self.aligns,
                )
                .iter()
                .map(|lines| {
                    serde_json::json!({
                        "lines": lines.len(),
                        "demerits": lines.iter().map(|line| line.demerits).sum::<f64>(),
                        "worst_badness": lines.iter().map(|line| line.badness).fold(0.0, f64::max),
                    })
                })
                .collect::<Vec<_>>()
            } else {
                vec![]
            };
            let entry = serde_json::json!({
                "entity": entity.id(),
                "cut_at_start": cut.is_some_and(|(from, _)| from.is_some()),
                "cut_at_end": cut.is_some_and(|(_, to)| to.is_some()),
                "lines": measured.len(),
                "way": variant.0,
                "looseness": variant.1,
                "demerits": measured.iter().map(|line| line.demerits).sum::<f64>(),
                "badness": measured.iter().map(|line| (line.badness * 10.0).round() / 10.0).collect::<Vec<_>>(),
                // the ways that the page chose among, if the paragraph has any
                "ways": ways,
            });
            if let Some(log) = self.paragraphs_log.as_mut() {
                log.push(entry);
            }
        }
        // the place of every line
        let mut offset = PixelLength(content_offset.1);
        let mut line_tops: Vec<PixelLength> = vec![];
        for line in &measured {
            line_tops.push(offset);
            offset += line.height;
        }
        let ifc = self.inline_ctxs.get_mut(placed).expect("the paragraph has an inline context");
        // (what a patch of the text of the paragraph has to break it for again)
        let whole = cut.is_none() && variant.0 == 0 && ifc.lines.is_empty();
        ifc.written = match ifc.written {
            crate::layout::inline::Written::Not if whole => crate::layout::inline::Written::Whole { line_width, indent },
            _ => crate::layout::inline::Written::Other,
        };
        let first = ifc.push_lines(measured, self.entities);
        let ifc = ifc.view(self.break_points);
        let justified = ifc.text_align == TextAlign::Justify;
        let content_start = PixelLength(content_offset.0);
        let width = PixelLength(width);
        let lines: Vec<_> = ifc.lines[first..]
            .iter()
            .map(|line| {
                (
                    line.entity,
                    line.height,
                    (line.indent, ifc.indent_offset(line)),
                    ifc.line_extent(line),
                    // a line with a `leader()` fills the paragraph, whatever the alignment
                    ifc.leaders_on(line.from_break, line.to_break) > 0,
                    // (the alignment if it fits, and if it does not)
                    [true, false].map(|fits| ifc.line_align(line.from_break, line.to_break, fits)),
                )
            })
            .collect();

        let mut line_boxes: Vec<[f32; 4]> = vec![];
        let from_start = !cut.is_some_and(|(from, _)| from.is_some());
        let shape = if from_start { ifc.shape.clone() } else { vec![] };
        for (index, (line_entity, height, (indent, indent_offset), advance, has_leader, aligns)) in lines.into_iter().enumerate() {
            let (x0, w0) = (content_start + indent_offset, width - indent);
            // the floats beside the line
            let (x0, w0) = match shape.get(index) {
                Some(shape) => (x0 + shape.offset, (w0 - shape.reduction).max(PixelLength::ZERO)),
                None => (x0, w0),
            };
            let (x, w) = match aligns[usize::from(advance > w0)] {
                _ if has_leader => (x0, w0.max(advance)),
                TextAlign::Left | TextAlign::Start | TextAlign::End => (x0, advance),
                TextAlign::Right => (x0 + (w0 - advance), advance),
                TextAlign::Center => (x0 + crate::layout::inline::centered_offset(w0, advance), advance),
                TextAlign::Justify | TextAlign::JustifyAll => (x0, w0),
            };
            let y = line_tops[index];
            let (px, py, pw, ph) = frame.to_physical_px((x, y, w, height));
            line_boxes.push([px, py, pw, ph].map(PixelLength::to_px));
            self.set_position_px(line_entity, px, py, pw, ph, z);
            let position = *self.positions.get(line_entity).expect("line was just placed");
            self.fragment_tree.push(LayoutFragment::new(
                FragmentKind::Line, Some(placed), self.fragment_parent, self.page,
            ).with_entity(line_entity, position));
            self.emit(BlockLevelElement::Leaf(line_entity));
        }
        // (where the lines are, for the report of the choices of the pages)
        if let Some(entry) = self.paragraphs_log.as_mut().and_then(|log| log.last_mut()) {
            entry["boxes"] = serde_json::json!(line_boxes);
            entry["justified"] = serde_json::json!(justified);
        }
        Ok(())
    }
}

/// One page of the report of the choices of the pages: what the page is, what it costs and why,
/// and the paragraphs that are on it.
#[allow(clippy::too_many_arguments)]
fn page_report(
    start: &umbruch_paginate::PageStart,
    from: &umbruch_paginate::Position,
    to: &umbruch_paginate::Position,
    fill: &umbruch_paginate::PageFill,
    fragments: &[umbruch_paginate::PageFragment],
    choices: &[umbruch_paginate::Choice],
    objective: &umbruch_paginate::CssObjective,
    flow: &flow::Flow,
    paragraphs: Vec<serde_json::Value>,
    containers: Vec<serde_json::Value>,
    last: bool,
) -> serde_json::Value {
    use umbruch_paginate::Objective;
    let cost = objective.page_cost(fill, last).unwrap_or_default();
    let line_room = objective.line_room(fill);
    let unit = umbruch_paginate::CssCost::SLACK_UNIT;
    serde_json::json!({
        "page": start.index + 1,
        "kind": format!("{:?}", fill.kind),
        "from": format!("{from:?}"),
        "to": format!("{to:?}"),
        "block_size": fill.spec.block_size,
        "used": fill.used,
        "room": fill.spec.block_size - fill.used,
        "room_beside": fill.room_beside,
        "ends_with": format!("{:?}", fill.end_kind),
        "orphan_violation": fill.orphan_violation,
        "widow_violation": fill.widow_violation,
        "overflow": fill.overflow,
        "line_demerits_above_first_way": fill.line_demerits,
        "line_room": line_room,
        "cost": {
            "overflows": cost.overflows,
            "avoided_breaks": cost.avoided_breaks,
            "orphans_and_widows": cost.orphans_and_widows,
            "pages": cost.pages,
            // (the cube of the room in pixels)
            "slack": cost.slack as f64 / (unit * unit * unit),
        },
        "variants": choices
            .iter()
            .map(|choice| serde_json::json!({ "item": choice.item, "way": choice.variant }))
            .collect::<Vec<_>>(),
        "containers": containers,
        "paragraphs": paragraphs,
        "items": flow.items.len(),
    })
}

/// Whether the choices of the pages are written down (`--dump-pagination`).
static PAGINATION_REPORT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks for a report of the choices of the pages: [`take_pagination_report`] has it as JSON
/// after the layout.
pub fn report_pagination(on: bool) {
    PAGINATION_REPORT.store(on, std::sync::atomic::Ordering::Relaxed);
}

static PAGINATION_JSON: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The choices of the pages of the last layout as JSON, if they were asked for with
/// [`report_pagination`].
pub fn take_pagination_report() -> Option<String> {
    PAGINATION_JSON.lock().ok()?.take()
}

/// The numbers that decide how much a page gives up for better lines. They are the values of an
/// experiment, and can be changed to try others (`tools/looseness_bench.py`): the environment
/// variables `UMBRUCH_LINE_TOLERANCE` (the exchange rate of lines and room,
/// [`umbruch_paginate::CssObjective::line_tolerance`]) and `UMBRUCH_VARIANT_TOLERANCE` (the worst
/// badness of a line of another way to break a paragraph, [`umbruch_paginate::Variants`]).
#[derive(Debug, Copy, Clone)]
struct Tuning {
    line_tolerance: f64,
    variant_tolerance: f64,
    /// The fragments of a container that end earlier than the one that fills the page, which it
    /// offers the pages besides it (`UMBRUCH_EARLIER_FRAGMENTS`, 3 by default; 0 gives only the one that fills it).
    earlier_fragments: u32,
}

impl Tuning {
    fn from_environment() -> Self {
        let number = |name: &str, default: f64| match std::env::var(name) {
            Ok(value) => match value.parse::<f64>() {
                Ok(number) if number > 0.0 && number.is_finite() => {
                    log::info!("TUNING: {name} = {number}");
                    number
                }
                _ => {
                    log::warn!("{name} must be a positive number, not {value:?}");
                    default
                }
            },
            Err(_) => default,
        };
        Tuning {
            line_tolerance: number("UMBRUCH_LINE_TOLERANCE", umbruch_paginate::CssObjective::LINE_TOLERANCE),
            variant_tolerance: number("UMBRUCH_VARIANT_TOLERANCE", umbruch_paginate::Variants::TOLERANCE),
            earlier_fragments: match std::env::var("UMBRUCH_EARLIER_FRAGMENTS").ok().and_then(|value| value.parse().ok()) {
                Some(count) => count,
                None => 3,
            },
        }
    }
}

/// How well the lines of the document are broken: the badness of TeX (100 for a line that is
/// stretched or shrunk by its whole stretch), which is infinite for a line that does not fit.
#[derive(Debug, Default)]
struct LineStats {
    lines: usize,
    badness: f64,
    worst: f64,
    loose: usize,
}

impl LineStats {
    fn add(&mut self, badness: f64) {
        // (the badness of a line that cannot be stretched, as the last one, is not a measure)
        let badness = if badness.is_finite() { badness.min(10_000.0) } else { 10_000.0 };
        self.lines += 1;
        self.badness += badness;
        self.worst = self.worst.max(badness);
        self.loose += usize::from(badness > 100.0);
    }
}

/// A box whose content is laid out in logical coordinates and the place of the box in the
/// document, to turn the logical position of the boxes in it into physical ones.
#[derive(Debug, Copy, Clone)]
struct Frame {
    /// The flow of the content of the box.
    flow: Flow,
    /// The top left corner of the border box of the box in document coordinates.
    origin: Point<f32>,
    /// The inline and block size of the border box.
    inline_size: f32,
    block_size: f32,
}

impl Frame {
    /// The physical position in the document of a logical rectangle `(x, y, width, height)` that
    /// is relative to the border box.
    fn to_physical_px(&self, rect: (PixelLength, PixelLength, PixelLength, PixelLength)) -> (PixelLength, PixelLength, PixelLength, PixelLength) {
        let sizes = (PixelLength(self.inline_size), PixelLength(self.block_size));
        let (x, y, width, height) = self.flow.rect_to_physical(rect, sizes);
        (PixelLength(self.origin.x) + x, PixelLength(self.origin.y) + y, width, height)
    }

    /// The top left corner of the border box of a child that has `layout`, which is logical.
    fn child_origin(&self, layout: &taffy::Layout) -> Point<f32> {
        let (x, y, _, _) = self.to_physical_px((
            PixelLength(layout.location.x),
            PixelLength(layout.location.y),
            PixelLength(layout.size.width),
            PixelLength(layout.size.height),
        ));
        Point { x: x.to_px(), y: y.to_px() }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod subtree_tests;

#[cfg(test)]
mod tests {
    use super::*;

    use std::convert::TryInto;

    use crate::simple_dom::{Quantity::*, body, div, html};

    fn layout(html: &crate::simple_dom::Node, page_width: crate::simple_dom::Quantity) -> World {
        let mut world = html.construct();
        let page_width: PixelLength = page_width.try_into().unwrap();
        TaffyBlockLayout {
            root_entity: html.entity(),
            page_width,
            page_height: PixelLength(1000.0),
            margin: EdgeValues::all(PixelLength(0.0)),
            shrink_wrap: false,
        }
        .run(&mut world)
        .expect("taffy block layout failed");
        world
    }

    fn pos(x: f32, y: f32, width: f32, height: f32, z: i64) -> Position {
        Position {
            x: PixelLength(x),
            y: PixelLength(y),
            width: PixelLength(width),
            height: PixelLength(height),
            z: ZIndex(z),
            page: 0,
        }
    }

    #[test]
    fn vertical_stacking() {
        let html = &html(vec![
            div(vec![])
                .height(Px(10.0))
                .margin_top(Px(10.0))
                .margin_bottom(Px(30.0)),
            div(vec![]),
        ]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();
        let pos1: &Position = html[0].get(&positions);
        let pos2: &Position = html[1].get(&positions);
        assert_eq!(pos1.y, PixelLength(10.0));
        assert_eq!(pos2.y, PixelLength(50.0));
    }

    #[test]
    fn content_height_of_container_with_children() {
        let html = &html(vec![
            div(vec![]).height(Px(10.0)),
            div(vec![]).height(Px(40.0)),
        ]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();
        assert_eq!(html.get(&positions), &pos(0.0, 0.0, 100.0, 50.0, 1));
    }

    #[test]
    fn nested_elements() {
        let child = div(vec![]).height(Px(20.0)).margin_bottom(Px(30.0));
        let html = &html(vec![
            body(vec![
                div(vec![child.clone(), child])
                    .padding(Px(10.0))
                    .margin_top(Px(5.0)),
            ])
            .margin_left(Px(10.0)),
        ]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();

        let container: &Position = html["body"][0].get(&positions);
        assert_eq!(
            (container.x, container.y),
            (PixelLength(20.0), PixelLength(15.0))
        );

        let child1: &Position = html["body"][0][0].get(&positions);
        assert_eq!((child1.x, child1.y), (container.x, container.y));
        assert_eq!(child1.height, PixelLength(20.0));

        let child2: &Position = html["body"][0][1].get(&positions);
        assert_eq!(child2.x, container.x);
        assert_eq!(child2.y - child1.y, PixelLength(50.0));
        assert_eq!(child2.height, PixelLength(20.0));
    }

    #[test]
    fn left_margin() {
        let html = &html(vec![
            div(vec![div(vec![]).margin_left(Px(15.0))]).margin_left(Px(20.0)),
        ]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();
        assert_eq!(html["div"].get(&positions), &pos(20.0, 0.0, 80.0, 0.0, 2));
        assert_eq!(
            html["div"]["div"].get(&positions),
            &pos(35.0, 0.0, 65.0, 0.0, 3)
        );
    }

    #[test]
    fn margin_top_offsets_first_element() {
        let html = &html(vec![div(vec![]).margin_top(Px(10.0))]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();
        assert_eq!(html[0].get(&positions), &pos(0.0, 10.0, 100.0, 0.0, 2));
    }

    #[test]
    fn margin_collapsing() {
        let html = &html(vec![
            div(vec![]).height(Px(10.0)).margin_bottom(Px(30.0)),
            div(vec![]).height(Px(10.0)).margin_top(Px(10.0)),
        ]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();
        let pos2: &Position = html[1].get(&positions);
        assert_eq!(pos2.y, PixelLength(40.0));
    }

    #[test]
    fn percentage_width() {
        let html = &html(vec![
            div(vec![]).width(Percent(50.0)),
            div(vec![]).width(Percent(150.0)),
        ]);
        let world = layout(html, Px(100.0));
        let positions = world.read_storage::<Position>();
        assert_eq!(html[0].get(&positions), &pos(0.0, 0.0, 50.0, 0.0, 2));
        assert_eq!(html[1].get(&positions), &pos(0.0, 0.0, 150.0, 0.0, 2));
    }

    #[test]
    fn text_list_is_in_document_order() {
        let html = &html(vec![
            div(vec![]).height(Px(10.0)),
            div(vec![]).height(Px(10.0)),
        ]);
        let world = layout(html, Px(100.0));
        let text_list = world.read_resource::<TextList>();
        let starts: Vec<Entity> = text_list
            .list
            .iter()
            .filter_map(|element| match element {
                BlockLevelElement::ContainerStart(entity) => Some(*entity),
                _ => None,
            })
            .collect();
        assert_eq!(
            starts,
            vec![html.entity(), html[0].entity(), html[1].entity()]
        );
    }
}
