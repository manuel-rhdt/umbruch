//! The columns of a multi-column container.
//!
//! A multi-column container is a fragmentation context inside of another one: of the pages, or of the
//! columns of a container that it is in. The columns are the pages of a [`Problem`] over the
//! content of the container, and the kernel and the exact solver choose them as they choose
//! pages. The content can have containers in it, whose fragments are in the columns as the ones of
//! this container are on the pages. [`plan_columns`] chooses the columns from a place of the content on
//! (see `docs/pagination.md`, "Multi-column layout").
//!
//! The columns are the ones of a fragment of the container, which has some height available
//! ([`ColumnRoom::Fragment`]):
//!
//! - The columns of a fragment that does not end the container are as full as they can be. They are
//!   chosen by the exact solver with [`CssObjective`], so that `avoid`, orphans and widows are
//!   kept as far as possible. The fragment ends where its last column does, or at a forced break
//!   of the page level.
//! - The last fragment is balanced with `column-fill: balance` and `balance-all` (only it is
//!   balanced with `balance`), and the columns are filled in turn with `auto`. A fragment that ends
//!   at a forced break of the page level is balanced with `balance-all` only.
//!
//! Or they have all that is left of the content, in a container that is not split.
//!
//! The footnotes that are called for in the content and that the layout service reports to the kernel of the columns are
//! at the bottom of the columns, as the ones of a document are at the bottom of its pages: they take room from the
//! column that has their call, and are split or wait for the next column if there is too little. The ones that wait
//! after the last column are in the first columns of the next fragment. Columns that have all that is left of the
//! content have all its footnotes, too.

use crate::beside::Beside;
use crate::flow::{BoxRef, BreakKind, BreakLevel, FloatSide, FootnoteArea, Item, PageSpec, PageTable, Problem, Repeat, Variants};
use crate::kernel::{Choice, Kernel, PageFill, PageFragment, Solution};
use crate::service::{FootnoteCost, FootnoteFragment, LayoutService, PendingNote};
use crate::solver::{balance_into, fill_in_turn, ColumnCost, CssObjective, ExactSolver, Solver};
use crate::store::Jagged;
use crate::token::{ContainerCut, Position};

/// The numbers that the items of the content of a container have in its cuts: the containers in the
/// content are followed by the items that they have (see [`ContainerCut`]), and by a number for their end, where
/// floats or footnotes of them can still wait for a column.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Numbering {
    /// The containers in the content: the item, and how many numbers there are in it.
    inside: Vec<(u32, u32)>,
    /// How many numbers the items of the content have, with the ones in the containers.
    len: u32,
}

impl Numbering {
    /// The numbering of the content `items`. `len` says how many numbers the items of a container in it have
    /// ([`Numbering::len`]). A container that has no items, but offsets that it can be cut at, has one.
    pub fn new(items: &[Item], mut len: impl FnMut(BoxRef) -> u32) -> Self {
        let inside: Vec<(u32, u32)> = items
            .iter()
            .enumerate()
            .filter_map(|(item, entry)| match *entry {
                Item::Container { node, .. } => Some((item as u32, len(node) + 1)),
                _ => None,
            })
            .collect();
        let len = items.len() as u32 + inside.iter().map(|&(_, len)| len).sum::<u32>();
        Numbering { inside, len }
    }

    /// How many numbers the items have, with the ones in the containers among them.
    pub fn len(&self) -> u32 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The number of an item.
    pub fn number(&self, item: usize) -> u32 {
        let item = item as u32;
        item + self.inside.iter().take_while(|&&(container, _)| container < item).map(|&(_, len)| len).sum::<u32>()
    }

    /// The item that has the number or, if it is one in a container, the container, and the number that it
    /// is there.
    pub fn item(&self, number: u32) -> (usize, Option<u32>) {
        let mut before = 0;
        for &(container, len) in &self.inside {
            if number <= container + before {
                break;
            }
            let inside = number - (container + before) - 1;
            if inside < len {
                return (container as usize, Some(inside));
            }
            before += len;
        }
        ((number - before) as usize, None)
    }

    /// The cut of the container that is this position in its content.
    pub fn cut(&self, position: Position) -> ContainerCut {
        match position {
            Position::Item(item) => ContainerCut::at_item(self.number(item) as usize),
            Position::InParagraph { item, cut } => ContainerCut { cut: Some(cut), ..ContainerCut::at_item(self.number(item) as usize) },
            Position::InContainer { item, cut } => {
                let first = self.number(item) + 1;
                ContainerCut { item: first + cut.item, waiting: cut.waiting.map(|waiting| first + waiting), ..cut }
            }
        }
    }

    /// The position in the content that the cut is.
    pub fn position(&self, cut: ContainerCut) -> Position {
        match (self.item(cut.item), cut.cut) {
            ((item, Some(inside)), _) => {
                // (the floats that wait can be the ones of the container that this is the content of)
                let waiting = cut.waiting.and_then(|waiting| self.item(waiting).1);
                Position::InContainer { item, cut: ContainerCut { item: inside, waiting, ..cut } }
            }
            ((item, None), Some(cut)) => Position::InParagraph { item, cut },
            ((item, None), None) => Position::Item(item),
        }
    }
}

/// The flow of the content of a container.
#[derive(Debug, Copy, Clone)]
pub struct Content<'a> {
    pub items: &'a [Item],
    /// The header and the footer rows of the tables in it, which the columns repeat.
    pub repeats: &'a [Repeat],
    pub numbering: &'a Numbering,
}

/// The columns of a container: how many there are, how wide each is, and how they are filled.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Columns {
    pub count: usize,
    pub inline: f32,
    pub fill: ColumnFill,
    /// Whether the columns of a fragment are filled in turn ([`fill_in_turn`]) if that breaks no rule, and not
    /// chosen by the exact solver, which looks for the fragment with the least empty room. The number of questions
    /// about a container grows by about the number of the lines of a column with every container that it is in,
    /// so this is for the containers that are in another one or have some.
    pub in_turn: bool,
    /// The area at the bottom of a column that has footnotes: `None` for one that is as wide as the column and has
    /// no edges.
    pub footnote_area: Option<FootnoteArea>,
}

/// What the columns have room for.
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum ColumnRoom {
    /// The columns of a fragment, which are at most `available` high. What has no room in them
    /// is in the next fragment.
    Fragment {
        available: f32,
        /// How high they can be on a page that has nothing else ([`Room::fresh`](crate::Room::fresh)).
        fresh: f32,
        /// What is added to the fragment if it ends the container (the padding and the border at the
        /// bottom): the content of the last fragment is balanced in `available - bottom`.
        bottom: f32,
        /// Whether a forced break of the page level ends the fragment.
        page_breaks: bool,
    },
    /// The columns have all that is left of the content, and are this high.
    Fixed(f32),
    /// The columns have all that is left of the content, and are as high as they have to be. All of the
    /// content below each other is about `content` high.
    Content { content: f32 },
}

/// The value of `column-fill`.
/// https://www.w3.org/TR/css-multicol-1/#cf
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum ColumnFill {
    /// Only the last fragment is balanced.
    #[default]
    Balance,
    /// Every fragment that is not full is balanced: the last one, and one that ends at a forced
    /// break.
    BalanceAll,
    /// The columns are filled in turn.
    Auto,
}

/// The columns of a fragment. A caller keeps one for the plans that it asks for
/// ([`plan_columns`] writes into it), so that its room is kept.
#[derive(Debug, Clone, PartialEq)]
pub struct FragmentPlan {
    /// The start and the end of every column, in the flow of the content. There are fewer columns
    /// than the container has if the content ends sooner. The end of a column is the place where
    /// the next one starts, or the item behind the break that ends the fragment.
    pub columns: Vec<(Position, Position)>,
    /// Where the next fragment starts, or `None` if the content ends in this fragment.
    pub end: Option<ContainerCut>,
    /// The kind of the break that ends the fragment, and its level: a forced break of the page
    /// level ends what the container is in, too.
    pub end_kind: BreakKind,
    pub end_level: BreakLevel,
    /// All the content is in the columns, except for floats that wait for the next fragment.
    pub floats_left: bool,
    /// The height of the tallest column.
    pub height: f32,
    /// The height that the columns were chosen for: the one that decides what may be split, and which
    /// rows of a table are repeated.
    pub block_size: f32,
    /// The columns were filled in turn ([`Columns::in_turn`]).
    pub in_turn: bool,
    /// Some column is taller than the height that is available: it has an item that cannot be
    /// split.
    pub overflow: bool,
    /// A column of the fragment ends where it should not, or has too few lines of a paragraph.
    pub avoid_violation: bool,
    pub orphan_violation: bool,
    pub widow_violation: bool,
    /// What the columns do to the footnotes in them. (The ones that wait for the next fragment are in `end`.)
    pub footnotes: FootnoteCost,
    /// For every column, the ways to break its paragraphs that are not the first
    /// ([`Variants`]): a list for every column.
    pub choices: Jagged<Choice>,
    /// For every column, what it does because of the floats beside its text ([`Kernel::beside`]).
    pub beside: Jagged<Beside>,
    /// For every column, the fragments of the containers in it ([`Kernel::fragments`]).
    pub fragments: Jagged<PageFragment>,
    /// The extent that the content of every column has, with the floats and the footnotes in it.
    pub used: Vec<f32>,
    /// The floats in every column, in order: the ones that waited for a column first. The ones at
    /// the top are above the content of the column and the ones at the bottom below it. A list for
    /// every column.
    pub floats: Jagged<(BoxRef, FloatSide)>,
    /// The room that the floats and the footnotes of every column take (`used` has it, too).
    pub floats_used: Vec<f32>,
    /// The footnotes in every column, or the parts of them, in order: a list for every column.
    pub notes: Jagged<FootnoteFragment>,
}

impl Default for FragmentPlan {
    fn default() -> Self {
        FragmentPlan {
            columns: Vec::new(),
            end: None,
            end_kind: BreakKind::Allowed,
            end_level: BreakLevel::Column,
            floats_left: false,
            height: 0.0,
            block_size: 0.0,
            in_turn: false,
            overflow: false,
            avoid_violation: false,
            orphan_violation: false,
            widow_violation: false,
            footnotes: FootnoteCost::default(),
            choices: Jagged::default(),
            beside: Jagged::default(),
            fragments: Jagged::default(),
            used: Vec::new(),
            floats: Jagged::default(),
            floats_used: Vec::new(),
            notes: Jagged::default(),
        }
    }
}

impl FragmentPlan {
    /// The plan of no columns, with the room kept.
    fn clear(&mut self) {
        self.columns.clear();
        self.end = None;
        self.end_kind = BreakKind::Allowed;
        self.end_level = BreakLevel::Column;
        self.floats_left = false;
        self.height = 0.0;
        self.block_size = 0.0;
        self.in_turn = false;
        self.overflow = false;
        self.avoid_violation = false;
        self.orphan_violation = false;
        self.widow_violation = false;
        self.footnotes = FootnoteCost::default();
        self.choices.clear();
        self.beside.clear();
        self.fragments.clear();
        self.used.clear();
        self.floats.clear();
        self.floats_used.clear();
        self.notes.clear();
    }
}

/// The buffers of [`plan_columns`], which it keeps in the storage of the kernels
/// ([`Workspace`](crate::Workspace)).
#[derive(Default)]
pub(crate) struct PlanScratch {
    /// The items of the problems of the columns, and the rows that the columns repeat.
    items: Vec<Item>,
    repeats: Vec<Repeat>,
    solution: Solution,
    /// The pages of the first step of balancing.
    first_step: Vec<PageFill>,
    /// The columns as full as they can be, and the ones of another try.
    found: Planned,
    other: Planned,
    /// Where `found` is kept while other columns are balanced.
    kept: Planned,
}

/// Columns that are chosen for the content.
#[derive(Default)]
struct Planned {
    /// The height that they were chosen for.
    block_size: f32,
    in_turn: bool,
    fills: Vec<PageFill>,
    columns: Vec<(Position, Position)>,
    choices: Jagged<Choice>,
    beside: Jagged<Beside>,
    fragments: Jagged<PageFragment>,
    floats: Jagged<(BoxRef, FloatSide)>,
    /// Whether the content ends in the columns.
    ended: bool,
    /// Whether the last column ends at a forced break of the page level.
    page_break: bool,
    /// The first float that waits after the last column, and the footnotes that do.
    waiting: Option<usize>,
    waiting_notes: Vec<PendingNote>,
    /// The footnotes in every column.
    notes: Jagged<FootnoteFragment>,
}

impl Planned {
    /// Takes the columns of the pages `fills` of the solution of the kernel.
    fn record(&mut self, kernel: &mut Kernel<'_>, solution: &Solution) {
        self.columns.clear();
        self.columns.extend(
            solution.pages.iter().zip(&self.fills).map(|(page, fill)| (kernel.position(page.at), kernel.position(fill.end))),
        );
        self.ended = self.fills.last().is_some_and(|fill| kernel.ends_document(fill));
        // (columns that only have floats can end where they start: a break in front of that is the end of
        // the fragment before)
        self.page_break = !self.ended
            && self.fills.last().is_some_and(|fill| fill.end != kernel.first_page().at && kernel.is_page_break(fill.end));
        self.choices.clear();
        self.floats.clear();
        self.beside.clear();
        self.fragments.clear();
        self.notes.clear();
        self.waiting_notes.clear();
        let (beside, containers) = (kernel.has_floats_beside(), kernel.has_containers());
        for (page, fill) in solution.pages.iter().zip(&self.fills) {
            for &choice in kernel.choices(fill.choices) {
                self.choices.push_growing(choice);
            }
            self.choices.end_list_growing();
            for float in kernel.float_boxes_of(fill.placed).filter(|&(_, side)| side != FloatSide::Footnote) {
                self.floats.push_growing(float);
            }
            self.floats.end_list_growing();
            for note in kernel.footnotes_of(fill.placed) {
                self.notes.push_growing(note);
            }
            self.notes.end_list_growing();
            if beside {
                for &entry in kernel.beside(page, fill) {
                    self.beside.push_growing(entry);
                }
            }
            self.beside.end_list_growing();
            if containers {
                for &fragment in kernel.fragments(page, fill.end) {
                    self.fragments.push_growing(fragment);
                }
            }
            self.fragments.end_list_growing();
        }
        // the floats and the footnotes that wait after the last column go on in the next fragment
        self.waiting = None;
        if let Some(last) = self.fills.last() {
            self.waiting = kernel.first_waiting_float(last.carry);
            self.waiting_notes.extend(kernel.pending_notes_of(last.carry));
        }
    }

    /// The cost of the worst column, and the height of the tallest.
    fn cost(&self, line_tolerance: f64) -> (ColumnCost, f32) {
        let costs = self.fills.iter().map(|fill| ColumnCost::of(fill, line_tolerance));
        (costs.fold(ColumnCost::default(), ColumnCost::max), self.fills.iter().map(|fill| fill.used).fold(0.0, f32::max))
    }
}

/// The storage of `plan_columns`, from the storage that the service lends to kernels.
fn take_scratch(service: &mut dyn LayoutService) -> PlanScratch {
    let mut workspace = service.take_workspace();
    let scratch = std::mem::take(&mut workspace.plan);
    service.return_workspace(workspace);
    scratch
}

fn return_scratch(service: &mut dyn LayoutService, scratch: PlanScratch) {
    let mut workspace = service.take_workspace();
    workspace.plan = scratch;
    service.return_workspace(workspace);
}

/// The columns that have the content of a container from `from` on (`None`: from its start), as far as
/// there is `room`, written into `plan`. The service answers for the content, laid out as wide as a
/// column.
pub fn plan_columns(
    service: &mut dyn LayoutService,
    content: Content<'_>,
    columns: Columns,
    from: Option<ContainerCut>,
    room: ColumnRoom,
    variants: Variants,
    plan: &mut FragmentPlan,
) {
    plan.clear();
    let (waiting_notes, from) = match from {
        Some(cut) => {
            let (notes, cut) = service.take_notes(cut);
            (notes, Some(cut))
        }
        None => (vec![], None),
    };
    let start = from.map_or(Position::Item(0), |cut| content.numbering.position(cut));
    // (not the floats of a container in the content)
    let waiting = from
        .and_then(|cut| cut.waiting)
        .and_then(|number| match content.numbering.item(number) {
            (item, None) => Some(item),
            _ => None,
        });
    // (floats and footnotes that wait get columns of their own at the end of the content)
    let nothing_waits = waiting.is_none() && waiting_notes.is_empty();
    if matches!(start, Position::Item(item) if item >= content.items.len()) && nothing_waits {
        return;
    }
    let mut scratch = take_scratch(service);
    let columns = Columns { count: columns.count.max(1), ..columns };
    let fresh = match room {
        ColumnRoom::Fragment { fresh, .. } => Some(fresh),
        _ => None,
    };
    let mut planner = Planner { service, content, columns, start, waiting, waiting_notes, fresh, variants, scratch: &mut scratch };
    match room {
        ColumnRoom::Fragment { available, bottom, page_breaks, .. } => planner.fragment(available, bottom, page_breaks, plan),
        ColumnRoom::Fixed(height) => planner.rest(Some(height), height, plan),
        ColumnRoom::Content { content } => planner.rest(None, content, plan),
    }
    return_scratch(service, scratch);
}

/// What [`plan_columns`] is asked.
struct Planner<'p> {
    service: &'p mut dyn LayoutService,
    content: Content<'p>,
    columns: Columns,
    start: Position,
    waiting: Option<usize>,
    waiting_notes: Vec<PendingNote>,
    /// See [`ColumnRoom::Fragment`].
    fresh: Option<f32>,
    variants: Variants,
    scratch: &'p mut PlanScratch,
}

impl Planner<'_> {
    /// Solves the problem of columns that are `block_size` high and have the first `length` items of the
    /// content, and writes the columns to `found` (or to `other`). Whether there are any.
    fn solve(
        &mut self,
        block_size: f32,
        length: usize,
        kind: impl FnOnce(Problem) -> Problem,
        solver: impl FnOnce(&mut Kernel<'_>, &mut Solution, &mut Vec<PageFill>),
        other: bool,
    ) -> bool {
        let PlanScratch { items, repeats, solution, first_step, found, other: second, .. } = &mut *self.scratch;
        let into = if other { second } else { found };
        // (the problem has the buffers while it is solved)
        let (mut own_items, mut own_repeats) = (std::mem::take(items), std::mem::take(repeats));
        own_items.clear();
        own_items.extend_from_slice(&self.content.items[..length]);
        own_repeats.clear();
        own_repeats.extend_from_slice(self.content.repeats);
        let block_size = block_size.max(0.0);
        let mut table = PageTable::uniform(PageSpec { inline_size: self.columns.inline, block_size });
        if let Some(area) = self.columns.footnote_area {
            table = table.with_footnote_area(move |_, _| Some(area));
        }
        let problem = kind(
            Problem { fresh: self.fresh, ..Problem::new(table, own_items) }
                .with_repeats(own_repeats)
                .with_variants(self.variants.extra, self.variants.tolerance)
                .with_line_tolerance(self.variants.line_tolerance)
                .with_level(BreakLevel::Column)
                .with_page_limit(self.columns.count)
                .starting_at(self.start)
                .with_waiting(self.waiting)
                .with_waiting_notes(self.waiting_notes.clone()),
        );
        let ok = {
            let mut kernel = Kernel::new(&problem, self.service);
            solver(&mut kernel, solution, first_step);
            if problem.fragment {
                // The floats and the footnotes that wait at the end of the content are in more columns than there
                // are, if the content cannot end sooner. Those columns are not in this fragment.
                solution.pages.truncate(self.columns.count + 1);
                solution.choices.truncate(self.columns.count);
            }
            let ok = kernel.realize_into(solution, &mut into.fills).is_ok();
            if ok {
                (into.block_size, into.in_turn) = (block_size, false);
                into.record(&mut kernel, solution);
            }
            ok
        };
        (*items, *repeats) = (problem.items, problem.repeats);
        ok
    }

    /// The columns as full as they can be, in turn.
    fn filled(&mut self, block_size: f32, page_breaks: bool, other: bool) -> bool {
        let objective = CssObjective { columns: Some(self.columns.count), ..CssObjective::default() };
        let mut in_turn = self.columns.in_turn;
        let ok = self.solve(
            block_size,
            self.content.items.len(),
            |problem| Problem { page_breaks, ..problem.as_fragment() },
            |kernel, solution, _| {
                in_turn = in_turn && fill_in_turn(kernel, solution);
                if !in_turn {
                    ExactSolver::new(objective).solve_into(kernel, solution);
                }
            },
            other,
        );
        let PlanScratch { found, other: second, .. } = &mut *self.scratch;
        (if other { second } else { found }).in_turn = ok && in_turn;
        ok
    }

    /// Balanced columns that have the first `length` items of the content, in `other`.
    ///
    /// A container in the content ends where it fills a column of the height that it is asked for, or a
    /// little earlier, and not anywhere, and a float goes to the column that it is called for in if it has room there. So
    /// the columns are balanced for lower heights, too, as long as that makes the tallest one less high and they break no
    /// more rules: first for the height that all of them have if they are as high as each other, and if that is too low, the
    /// height is searched by bisection.
    fn balanced(&mut self, block_size: f32, length: usize, page_breaks: bool) -> bool {
        let balance = |planner: &mut Self, height: f32, other: bool| {
            // (what sticks out of a box and has no room in lower columns has some in the ones that are as high as they can be)
            let fresh = Some(planner.fresh.map_or(block_size, |fresh| fresh.max(block_size)));
            planner.solve(height, length, |problem| Problem { page_breaks, fresh, ..problem }, balance_into, other)
        };
        if !balance(self, block_size, true) {
            return false;
        }
        let scope = crate::Scope { root: None, inline: self.columns.inline };
        let depends = |item: &Item| match *item {
            Item::Container { node, .. } => self.service.kept_whole(node, scope).is_none(),
            Item::Float { .. } => true,
            _ => false,
        };
        if !self.content.items[..length].iter().any(depends) {
            return true;
        }
        // (`found` has the columns of the caller)
        let PlanScratch { found, kept, .. } = &mut *self.scratch;
        std::mem::swap(found, kept);
        let tolerance = self.variants.line_tolerance;
        let (mut best, tallest) = self.scratch.other.cost(tolerance);
        let mut high = tallest.min(block_size);
        let total: f32 = self.scratch.other.fills.iter().map(|fill| fill.used).sum();
        // (rounded up, so that a sum of heights has room in it)
        let equal = (total / self.columns.count as f32 * 64.0).ceil() / 64.0;
        let mut low = equal;
        const TRIES: usize = 12;
        for index in 0..TRIES {
            let height = match index {
                0 if equal < high => equal,
                0 => break,
                _ if high - low <= 1.0 => break,
                _ => (low + high) / 2.0,
            };
            let better = balance(self, height, false).then(|| self.scratch.found.cost(tolerance)).filter(|(cost, _)| *cost < best);
            match better {
                Some((cost, tallest)) => {
                    (best, high) = (cost, tallest.min(height));
                    std::mem::swap(&mut self.scratch.found, &mut self.scratch.other);
                    if index == 0 {
                        break;
                    }
                }
                None => low = height,
            }
        }
        let PlanScratch { found, kept, .. } = &mut *self.scratch;
        std::mem::swap(found, kept);
        true
    }

    /// All the content in one column: what is left if the columns cannot be chosen.
    fn give_up(&self, height: f32, plan: &mut FragmentPlan) {
        plan.columns.push((self.start, Position::Item(self.content.items.len())));
        plan.choices.end_list_growing();
        plan.beside.end_list_growing();
        plan.fragments.end_list_growing();
        plan.floats.end_list_growing();
        plan.notes.end_list_growing();
        plan.used.push(height);
        plan.floats_used.push(0.0);
        (plan.height, plan.block_size) = (height, height);
    }

    /// See [`ColumnRoom::Fragment`].
    fn fragment(&mut self, available: f32, bottom: f32, page_breaks: bool, plan: &mut FragmentPlan) {
        // The columns of a fragment that is as full as it can be. A fragment that ends the container
        // has the padding and the border at the bottom, too, so it has less room.
        let length = self.content.items.len();
        let room = (available - bottom).max(0.0);
        if !self.filled(room, page_breaks, false) {
            return self.give_up(available.max(0.0), plan);
        }
        // Whether all the content is in the columns, but floats still wait. (Footnotes that wait would have
        // been in the columns if there was room for them.)
        let only_floats_left = |planned: &Planned| {
            planned.waiting.is_some() && planned.columns.last().is_some_and(|&(_, end)| end == Position::Item(length))
        };
        // there is no room for the bottom edge, but there is for the content: the container does not
        // end here, either (the content of the last fragment is in `room`)
        if !self.scratch.found.ended && bottom > 0.0 && self.filled(available, page_breaks, true) {
            let PlanScratch { found, other, .. } = &mut *self.scratch;
            let ends = other.ended || (only_floats_left(other) && !only_floats_left(found));
            if !ends {
                std::mem::swap(found, other);
            }
        }
        let found = &self.scratch.found;
        let (mut ended, mut waiting) = (found.ended, found.waiting);
        let mut waiting_notes = found.waiting_notes.clone();
        // (how the last column ends is how the fragment does, whatever the columns are made into)
        let mut end_kind = if ended {
            BreakKind::Allowed
        } else {
            found.fills.last().map_or(BreakKind::Allowed, |fill| fill.end_kind)
        };

        // Where the fragment ends in the content, and whether it ends at a forced break of the page
        // level (which is behind the item that is the end of the last column, or in a container).
        let last_end = found.columns.last().map(|&(_, end)| end);
        let page_break = found.page_break;
        let floats_left = only_floats_left(found);
        // the content up to the end of the container or up to the break
        let content = match last_end {
            Some(Position::Item(item)) if page_break => Some(item - 1),
            _ if page_break => None,
            _ => Some(length),
        };
        let balanced = match self.columns.fill {
            ColumnFill::Auto => false,
            ColumnFill::Balance => ended || floats_left,
            ColumnFill::BalanceAll => ended || floats_left || page_break,
        };
        if let (true, Some(content)) = (balanced, content) {
            let size = if ended || floats_left { room } else { available };
            if self.balanced(size, content, page_breaks) {
                let PlanScratch { found, other, .. } = &mut *self.scratch;
                // The balanced columns have all the floats and footnotes that are called for in front of the
                // break or of the end. If there is no room for the ones that wait there, the columns stay as they
                // are, and what waits goes on in the next fragment.
                let nothing_waits = waiting.is_none() && waiting_notes.is_empty();
                let fits = nothing_waits || !other.fills.iter().any(|fill| fill.overflow);
                if fits {
                    waiting = None;
                    waiting_notes.clear();
                    if floats_left {
                        (ended, end_kind) = (true, BreakKind::Allowed);
                    }
                    // the last column ends where the fragment does
                    if let (Some(entry), Some(last)) = (other.columns.last_mut(), last_end) {
                        entry.1 = last;
                    }
                    std::mem::swap(found, other);
                }
            }
        }

        let numbering = self.content.numbering;
        plan.end = last_end
            .filter(|_| !ended)
            .map(|position| {
                let cut = numbering.cut(position);
                let cut = match waiting {
                    Some(item) => cut.with_waiting(Some(numbering.number(item))),
                    None => cut,
                };
                self.service.leave_notes(cut, &waiting_notes)
            });
        plan.end_kind = end_kind;
        plan.end_level = if page_break { BreakLevel::Page } else { BreakLevel::Column };
        plan.floats_left = floats_left && !ended;
        self.write(plan);
    }

    /// See [`ColumnRoom::Fixed`] and [`ColumnRoom::Content`]: the columns that have a `height`, or the
    /// ones that are as high as they have to be, for content that is `content` high.
    fn rest(&mut self, height: Option<f32>, content: f32, plan: &mut FragmentPlan) {
        let content = content + self.notes_extent();
        let length = self.content.items.len();
        let count = self.columns.count;
        let mut bound = match height {
            Some(height) => height,
            // The columns are not much higher than the content divided by their number, unless
            // something has to be kept together. The bound grows if it is too small.
            None => (content / count as f32 * 1.15).min(content) + 1.0,
        };
        // `column-fill: auto` fills the columns in turn, but only if the height is constrained:
        // otherwise the columns are balanced all the same (and the lines in front of spanners
        // always are, which have no height)
        let auto = self.columns.fill == ColumnFill::Auto && height.is_some();
        loop {
            let ok = if auto {
                let objective =
                    CssObjective { columns: Some(count), line_tolerance: self.variants.line_tolerance, ..CssObjective::default() };
                self.solve(bound, length, |problem| problem, |kernel, solution, _| ExactSolver::new(objective).solve_into(kernel, solution), false)
            } else {
                let ok = self.balanced(bound, length, false);
                std::mem::swap(&mut self.scratch.found, &mut self.scratch.other);
                ok
            };
            if !ok {
                return self.give_up(content, plan);
            }
            // Within the bound, nothing was found that keeps all the rules, and there is room for a
            // taller column: look again with a higher bound.
            let broken = |fill: &PageFill| fill.breaks_a_rule() || fill.passed_breaks > 0 || fill.footnote_cost() != FootnoteCost::default();
            let broken = self.scratch.found.fills.iter().any(broken);
            if height.is_none() && broken && bound < content + 1.0 {
                bound = (bound * 1.6).min(content + 1.0);
                continue;
            }
            return self.write(plan);
        }
    }

    /// How high the footnotes of the content are with the ones that wait, if every column has some of them.
    fn notes_extent(&mut self) -> f32 {
        let Planner { service, content, columns, waiting_notes, .. } = self;
        let scope = crate::Scope { root: None, inline: columns.inline };
        let mut notes = waiting_notes.clone();
        for (item, entry) in content.items.iter().enumerate() {
            let calls = match *entry {
                Item::Paragraph { id, .. } => service.footnote_calls(id, None, None),
                Item::Box { .. } => service.box_footnote_calls(item),
                Item::Container { node, .. } => service.container_footnote_calls(node, None, None, scope),
                _ => continue,
            };
            notes.extend(calls.iter().map(|call| PendingNote::new(call.note)));
        }
        if notes.is_empty() {
            return 0.0;
        }
        let (inline, overhead) = columns.footnote_area.map_or((columns.inline, 0.0), |area| (area.inline_size, area.overhead));
        let parts = notes.iter().filter_map(|note| service.footnote_part(note.note, note.start, inline, f64::MAX / 4.0, true));
        parts.map(|part| part.used).sum::<f64>() as f32 + overhead * columns.count as f32
    }

    /// Writes the columns that were found to the plan.
    fn write(&self, plan: &mut FragmentPlan) {
        let found = &self.scratch.found;
        let count = found.fills.len();
        for (index, fill) in found.fills.iter().enumerate() {
            plan.orphan_violation |= fill.orphan_violation;
            plan.widow_violation |= fill.widow_violation;
            // (how the last column ends is how the fragment does)
            plan.avoid_violation |= fill.end_kind == BreakKind::Avoid && index + 1 < count;
            plan.overflow |= fill.overflow;
            plan.footnotes = plan.footnotes.plus(fill.footnote_cost());
            plan.height = plan.height.max(fill.used);
            plan.used.push(fill.used);
            plan.floats_used.push(fill.floats_used);
        }
        (plan.block_size, plan.in_turn) = (found.block_size, found.in_turn);
        plan.columns.extend_from_slice(&found.columns);
        copy(&found.choices, &mut plan.choices);
        copy(&found.floats, &mut plan.floats);
        copy(&found.notes, &mut plan.notes);
        copy(&found.beside, &mut plan.beside);
        copy(&found.fragments, &mut plan.fragments);
    }
}

fn copy<T: Copy>(from: &Jagged<T>, to: &mut Jagged<T>) {
    for list in from.iter() {
        for &item in list {
            to.push_growing(item);
        }
        to.end_list_growing();
    }
}
