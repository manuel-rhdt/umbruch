use crate::beside::{contexts, same_floats, same_frames, Beside, Frame, PlacedFloat, Scope};
use crate::flow::{BoxRef, BreakKind, BreakLevel, FloatSide, Item, PageKind, PageSpec, Problem};
use crate::service::{ContainerFloat, FootnoteCost, LayoutService, PendingNote, Room};
use crate::token::{BreakToken, ContainerCut, Cut, Interner, Position};
use crate::columns::PlanScratch;
use crate::store::{Chain, Chains, Numbered};
use rustc_hash::FxHashMap as HashMap;
use crate::store::Jagged;
use std::any::Any;
use std::rc::Rc;

/// A page that starts at a place of the flow.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct PageStart {
    pub at: BreakToken,
    /// The page number, starting at 0. It gives the kind of the page.
    pub index: usize,
    /// The floats and notes that have content waiting from earlier pages
    /// ([`PageFill::carry`] of the page in front of this one).
    pub carry: FloatList,
}

/// A page from its start to one of the places where it can end.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PageFill {
    /// Where the page ends, and the next one starts.
    pub end: BreakToken,
    pub spec: PageSpec,
    /// The kind of the page.
    pub kind: PageKind,
    /// The number of the page in its problem, from 0: the column, for the columns of a fragment
    /// (where the number of pages is limited, and a page can only be told from the others by its
    /// number). Where it is not limited, a page that is found again for another number keeps the
    /// first one, so it means nothing.
    pub index: usize,
    /// The extent of the content of the page.
    pub used: f32,
    /// The empty room beside the floats that reach below the text of the page, as the height that it has
    /// at the full width of the page. It is part of `used`, because the page is as high as its floats.
    pub room_beside: f32,
    pub end_kind: BreakKind,
    /// The page has fewer lines of the paragraph that it ends in than `orphans`.
    pub orphan_violation: bool,
    /// The page has fewer lines of the paragraph that it starts in than `widows`.
    pub widow_violation: bool,
    /// A single unbreakable item is taller than the page.
    pub overflow: bool,
    /// How many forced breaks the page has in the middle: the last page that there can be takes all that is left.
    pub passed_breaks: u32,
    /// The page ends in a container of which only floats are left ([`Fragment::floats_left`](crate::Fragment)).
    pub floats_left: bool,
    /// If the page ends after a line that ends in a hyphen: where that line should not be the
    /// last one (`hyphenate-limit-last`), and its height. The cost of the page counts it (see
    /// [`CssObjective`](crate::CssObjective)).
    pub hyphen_end: crate::HyphenLimit,
    pub hyphen_extent: f32,
    /// The demerits of the lines of the paragraphs on the page, where the page chooses among ways
    /// to break them ([`Variants`](crate::Variants)), and 0 where it does not. A page that has a
    /// part of a paragraph has the demerits of those lines.
    pub line_demerits: f64,
    /// The mean extent of the lines whose demerits are counted.
    pub line_extent: f32,
    /// The ways to break the paragraphs on the page that are not the first
    /// ([`Kernel::choices`]).
    pub choices: ChoiceId,
    /// The room that the floats and footnotes on the page take; `used` has it, too.
    pub floats_used: f32,
    /// Number of unsatisfied line or block footnote constraints on this page, and of the footnote areas on it that are
    /// higher than their `max-height`, which the last page of a limited number can have.
    /// These three count the footnotes in the columns of the containers on the page, too.
    pub footnote_policy_violations: u32,
    /// Number of unstarted notes carried over each physical page boundary.
    pub footnote_start_delay: u32,
    /// Number of footnotes split at the end of the page.
    pub footnote_penalty: u32,
    /// The margin behind the content: of a float beside the text that ends the page, and on the last
    /// page the one at the end of the document. It is no part of `used`. The one at the end of the
    /// document does not need room; the one of a float does, if the float can be on the next page.
    pub end_margin: f32,
    /// The room that the repeated header of a table takes at the top of the page and the repeated
    /// footer behind its last row; `used` has it, too.
    pub repeated: f32,
    /// The floats and footnotes on the page, in the order of the flow: the ones that were waiting for it first
    /// ([`Kernel::floats`]).
    pub placed: FloatList,
    /// The floats and note continuations that wait for a later page.
    pub carry: FloatList,
}

/// The way that a paragraph on a page is broken, if it is not the first of the ways that the
/// layout service gives ([`LayoutService::variants`](crate::LayoutService::variants)): the item of
/// the flow and the number in the list. The list is the one for the paragraph from the cut that
/// the page starts at, if it starts in the paragraph, and from its start if not.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct Choice {
    pub item: usize,
    pub variant: usize,
}

/// A list of [`Choice`]s, which the kernel keeps. The first way for every paragraph is
/// [`ChoiceId::NONE`].
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct ChoiceId(pub u32);

impl ChoiceId {
    pub const NONE: ChoiceId = ChoiceId(0);
}

/// A list of floats, by the numbers of their items in the flow, which the kernel keeps. The empty
/// list is [`FloatList::NONE`].
///
/// A page has two of them: the floats that it shows ([`PageFill::placed`]), and the floats that
/// are called for on it or before it and wait for a later page ([`PageFill::carry`]). As in TeX,
/// the second list is what the next page starts with, so it is part of what a search tells apart
/// about a page ([`Kernel::slot`]).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct FloatList(pub u32);

impl FloatList {
    pub const NONE: FloatList = FloatList(0);
}

impl PageFill {
    /// Whether the page does not fit, ends where a break should be avoided, or has too few lines
    /// of a paragraph at its start or end.
    pub fn breaks_a_rule(&self) -> bool {
        self.overflow
            || self.end_kind == BreakKind::Avoid
            || self.orphan_violation
            || self.widow_violation
    }

    /// What the page does to the footnotes on it.
    pub fn footnote_cost(&self) -> FootnoteCost {
        FootnoteCost {
            policy_violations: self.footnote_policy_violations,
            start_delay: self.footnote_start_delay,
            splits: self.footnote_penalty,
        }
    }
}

/// A fragment of a container that is on a page: what the layout of the page needs to know to lay
/// out the container. The kernel asked the layout service for it when it listed the page
/// ([`Kernel::fragments`]).
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PageFragment {
    pub container: BoxRef,
    /// Where the fragment starts in the container: `None` at its start.
    pub from: Option<ContainerCut>,
    /// What the container was laid out in, and the room that was left on the page for the fragment.
    pub scope: Scope,
    pub room: Room,
    /// Where the next fragment starts: `None` if the container ends in this one.
    pub end: Option<ContainerCut>,
}

/// The pages of a document: the place where each page starts and its number, the first being the
/// start of the document. The last page ends at the end of the document. A number that is
/// missing is an empty page that a break to a left or right page has made (see
/// [`Kernel::next_page`]).
///
/// The problem of a fragment of a container ([`Problem::fragment`]) does not end at the end of
/// the document: its solution has one more entry, which is not a page but the place where the
/// last page ends, as the start of the page that would follow it ([`Solution::fragment_end`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Solution {
    pub pages: Vec<PageStart>,
    /// The way to break the paragraphs of every page, if it is not the first way for all of them,
    /// by the number of the page ([`PageFill::choices`]). Empty if it is.
    pub choices: Vec<ChoiceId>,
}

impl Solution {
    /// The pages, with the first way to break every paragraph.
    pub fn new(pages: Vec<PageStart>) -> Self {
        Solution { pages, choices: vec![] }
    }

    /// The pages of a fragment of a container, and where the last of them ends.
    pub fn fragment_end(&self) -> Option<(&[PageStart], PageStart)> {
        self.pages.split_last().map(|(end, pages)| (pages, *end))
    }
}

/// Why a [`Solution`] is not valid.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// The first page does not start at the start of the document.
    FirstPage,
    /// The page with this number cannot end where the next one starts (or at the end of the
    /// document, if it is the last), or the next one does not have the number that it has to.
    NotACandidate { page: usize },
}

/// What the walks of a [`Kernel`] did: the instrument that measures the price of the ways to
/// break a paragraph ([`Problem::variants`]).
///
/// A *walk* lists the pages that can start at a place ([`Kernel::candidates`]) and is the unit
/// that the page search pays for a way: it is what a page end costs, and the ways are the factor
/// that each paragraph on the page multiplies it by. `labels` counts the pairs of a way and a
/// label of the walk that the walk expands, which is what a way really costs.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct WalkStats {
    /// The walks that the kernel made.
    pub walks: u64,
    /// The (way, label) pairs that the walks expanded.
    pub labels: u64,
}

impl WalkStats {
    /// The work that this kernel did after `earlier` did.
    pub fn since(&self, earlier: &WalkStats) -> WalkStats {
        WalkStats { walks: self.walks - earlier.walks, labels: self.labels - earlier.labels }
    }
}

/// The rules of fragmentation.
///
/// The places where a page can start or end are the start and the end of the document, the
/// breaks between items and the cuts of paragraphs. The cuts of a paragraph are only known to
/// the layout service and depend on the width of the page, so they are numbered when they are
/// first asked for.
pub struct Kernel<'a> {
    problem: &'a Problem,
    service: &'a mut dyn LayoutService,
    tokens: Interner,
    left_right_matter: bool,
    /// The start of the first page.
    first: BreakToken,
    /// The floats that wait at the start of the first page.
    first_carry: FloatList,
    /// While a page that ends at any cut of a paragraph is listed ([`Kernel::fill_at`]): the
    /// paragraph and the cut.
    force_end: Option<(usize, Cut)>,
    /// The forced breaks that the walk has passed ([`PageFill::passed_breaks`]).
    passed_breaks: u32,
    /// The lists of choices that pages have, by their number; the first is the empty one.
    choices: Numbered<Choice>,
    /// Page insertions whose anchors are inside a flow item. Their keys in placement lists are
    /// offset by the length of the main flow.
    insertions: Vec<Insertion>,
    pending_notes: HashMap<PendingNote, usize>,
    placed_notes: HashMap<(PendingNote, Option<Position>, u64), usize>,
    /// By the item of the container: the numbers of its floats.
    hoisted_of: HashMap<usize, std::ops::Range<usize>>,
    /// The formatting contexts beside whose edges floats matter: the items that start and end each
    /// ([`contexts`]).
    contexts: Vec<(usize, usize)>,
    /// The lists of floats that pages have, by their number; the first is the empty one.
    float_lists: Numbered<usize>,
    /// The pages of the last walk ([`Kernel::candidates`]).
    listed: Fills,
    /// The buffers of a walk over the content of a page, kept for the next walk.
    walk_buffers: WalkBuffers,
    /// How far the floats beside the text reach on the first page that is listed by a walk.
    accepted_reach: f64,
    /// The extent of the content on this page, without these floats.
    accepted_text: f64,
    /// The buffers of the searches of solvers, one of each type ([`Kernel::take_search`]).
    searches: Vec<Box<dyn Any>>,
    /// The buffers of plans of columns, which the kernel keeps for the service.
    plan: PlanScratch,
    /// What the walks of this kernel did ([`WalkStats`]).
    stats: WalkStats,
    /// While a walk leaves the notes out ([`Kernel::candidates_without_notes`]).
    without_notes: Option<WithoutNotes>,
    /// The first item that calls for a footnote, once it is known ([`Kernel::calls_up_to`]).
    first_call: Option<usize>,
    /// By the width of a page: how much shorter the content can get ([`Kernel::dip`]).
    dips: Vec<(u32, f64)>,
    /// The places in the containers of columns where a fragment ends at a forced break of the page level
    /// ([`Kernel::is_page_break`]).
    page_breaks: Vec<BreakToken>,
}

/// What a walk that leaves the notes out knows about the pages that it lists.
#[derive(Debug, Copy, Clone, Default)]
struct WithoutNotes {
    /// The extent of the first page that it listed.
    first: f64,
    /// Whether a page with notes can end where the walk lists no page.
    incomplete: bool,
}

/// The storage of a [`Kernel`]: the places, the lists and the notes that it numbers, and the
/// buffers of its walks and of the searches of the solvers. The layout service lends it to every
/// kernel it makes ([`LayoutService::take_workspace`]) and gets it back when the kernel is
/// dropped ([`LayoutService::return_workspace`]); the next kernel clears it and keeps its room.
#[derive(Default)]
pub struct Workspace {
    tokens: Interner,
    choices: Numbered<Choice>,
    insertions: Vec<Insertion>,
    pending_notes: HashMap<PendingNote, usize>,
    placed_notes: HashMap<(PendingNote, Option<Position>, u64), usize>,
    hoisted_of: HashMap<usize, std::ops::Range<usize>>,
    contexts: Vec<(usize, usize)>,
    float_lists: Numbered<usize>,
    listed: Fills,
    walk_buffers: WalkBuffers,
    searches: Vec<Box<dyn Any>>,
    pub(crate) plan: PlanScratch,
    dips: Vec<(u32, f64)>,
    page_breaks: Vec<BreakToken>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspace").field("tokens", &self.tokens.len()).finish_non_exhaustive()
    }
}

impl Drop for Kernel<'_> {
    fn drop(&mut self) {
        let workspace = Workspace {
            tokens: std::mem::take(&mut self.tokens),
            choices: std::mem::take(&mut self.choices),
            insertions: std::mem::take(&mut self.insertions),
            pending_notes: std::mem::take(&mut self.pending_notes),
            placed_notes: std::mem::take(&mut self.placed_notes),
            hoisted_of: std::mem::take(&mut self.hoisted_of),
            contexts: std::mem::take(&mut self.contexts),
            float_lists: std::mem::take(&mut self.float_lists),
            listed: std::mem::take(&mut self.listed),
            walk_buffers: std::mem::take(&mut self.walk_buffers),
            searches: std::mem::take(&mut self.searches),
            plan: std::mem::take(&mut self.plan),
            dips: std::mem::take(&mut self.dips),
            page_breaks: std::mem::take(&mut self.page_breaks),
        };
        self.service.return_workspace(workspace);
    }
}

/// The buffers that a walk over the content of a page ([`Kernel::walk_body`]) fills and clears
/// as it goes: the labels of the ways to break the paragraphs so far, the ways to break the
/// paragraph that it is at, and the labels behind that paragraph.
#[derive(Default)]
struct WalkBuffers {
    labels: Vec<Label>,
    ways: Vec<(usize, Rc<[crate::ParLine]>)>,
    behind: Vec<Label>,
    lists: WalkLists,
    /// The fragments of containers on the page so far.
    on_page: Vec<PageFragment>,
}

/// The lists of the labels of a walk, which share what they have in common ([`Chains`]), and
/// buffers that a list is put into in order where a page is listed. All of them are given up when
/// the next walk starts.
#[derive(Default)]
struct WalkLists {
    choices: Chains<Choice>,
    notes: Chains<PendingNote>,
    required_notes: Chains<BoxRef>,
    /// The floats that are placed and that wait.
    floats: Chains<usize>,
    /// The floats beside the text, the formatting contexts that the walk is in, and what a page that is
    /// recorded does because of the floats.
    beside: Chains<PlacedFloat>,
    frames: Chains<Frame>,
    decisions: Chains<Beside>,
    /// The extents of a container that is not split, by label.
    extents: Vec<f64>,
    note_buffer: Vec<PendingNote>,
    choice_buffer: Vec<Choice>,
    placed_buffer: Vec<usize>,
    carry_buffer: Vec<usize>,
    key_buffer: Vec<usize>,
    beside_buffer: Vec<PlacedFloat>,
    /// The room that the ways to break a paragraph were asked for last.
    asked_buffer: Vec<PlacedFloat>,
    decision_buffer: Vec<Beside>,
}

impl WalkLists {
    fn clear(&mut self) {
        self.choices.clear();
        self.notes.clear();
        self.required_notes.clear();
        self.floats.clear();
        self.beside.clear();
        self.frames.clear();
        self.decisions.clear();
    }
}

enum Insertion {
    ContainerFloat(ContainerFloat),
    PendingNote(PendingNote),
    Footnote(crate::FootnoteFragment),
}

/// How the notes of a page are placed ([`Kernel::fill_notes`]).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Notes {
    /// As many as there is room for below the text.
    BesideText,
    /// The page has nothing else, so the first one has to go on.
    Alone,
    /// All of them, whether there is room or not: no page follows.
    All,
}

/// What [`Kernel::fill_notes`] did; the keys of the notes that it placed and of the ones that wait
/// went into the buffers that it was given.
#[derive(Default)]
struct NoteFill {
    used: f64,
    splits: u32,
    start_delay: u32,
    /// The number of the keys that it added to the placed ones.
    placed: usize,
    /// There are more notes than `max-height` of the area allows ([`Notes::All`]).
    above_limit: bool,
}

/// How an end of a page is treated.
#[derive(Debug, Copy, Clone)]
struct Legal {
    kind: BreakKind,
    /// The lines of the paragraph that the page has in front of the cut, and the number that
    /// `orphans` asks for.
    cut: Option<(u32, u32)>,
    /// Whether a fragment of a container on the page broke the rules that it has inside.
    orphans: bool,
    widows: bool,
    /// The line that the page ends with ends in a hyphen that it should not (and its height).
    hyphen: crate::HyphenLimit,
    hyphen_extent: f32,
    blocks_cut: u32,
    /// Only floats are left of the container that the page ends in.
    floats_left: bool,
    /// What the fragments of containers on the page do to the footnotes in their columns.
    footnotes: FootnoteCost,
}

impl Legal {
    fn new(kind: BreakKind, cut: Option<(u32, u32)>) -> Self {
        Legal { kind, cut, orphans: false, widows: false, hyphen: crate::HyphenLimit::None, hyphen_extent: 0.0, blocks_cut: 0, floats_left: false, footnotes: FootnoteCost::default() }
    }

    /// The same, for a page that ends after `line`.
    fn after(self, line: &crate::ParLine) -> Self {
        Legal { hyphen: line.hyphen_limit, hyphen_extent: line.extent as f32, ..self }
    }
}

/// The pages that can start at a place, and if they are recorded, the fragments of containers that
/// are on each (a list for every page).
#[derive(Default)]
struct Fills {
    pages: Vec<PageFill>,
    fragments: Jagged<PageFragment>,
    beside: Jagged<Beside>,
}

impl Fills {
    fn clear(&mut self) {
        self.pages.clear();
        self.fragments.clear();
        self.beside.clear();
    }

    /// Adds a page, and with `record` the fragments on it (`fragments`, and `last` behind them) and
    /// what it does because of the floats beside the text.
    fn push(&mut self, page: PageFill, record: bool, fragments: &[PageFragment], last: Option<PageFragment>, beside: &[Beside]) {
        self.pages.push(page);
        // (the fragments are only recorded if there are some to ask for)
        if record {
            for &fragment in fragments.iter().chain(&last) {
                self.fragments.push_growing(fragment);
            }
            self.fragments.end_list_growing();
            for &beside in beside {
                self.beside.push_growing(beside);
            }
            self.beside.end_list_growing();
        }
    }
}

/// A place where the page that is walked can end.
#[derive(Debug, Copy, Clone)]
struct Found {
    token: BreakToken,
    legal: Legal,
    /// Whether the lines of the paragraph that the next fragment of a container starts with are
    /// fewer than `widows`.
    widows: bool,
    spec: PageSpec,
    kind: PageKind,
    index: usize,
}

/// What the walk through a page knows about the paragraph that the page starts in.
#[derive(Debug, Copy, Clone)]
struct StartParagraph {
    item: usize,
    widows: u32,
}

/// A way to break the paragraphs on the page that is walked, so far. Its lists are in the
/// [`WalkLists`] of the walk.
#[derive(Debug, Clone, Copy, Default)]
struct Label {
    /// The extent of the content of the page up to the last box or line.
    used: f64,
    /// `used` in front of [`Problem::blank_from`], if the page gets there.
    shown: Option<f64>,
    /// The demerits of the lines that are on the page.
    demerits: f64,
    /// The demerits that the same lines have in the first way to break their paragraphs (line by
    /// line, and none for the lines that it does not have): what the page has anyway. Only what
    /// the lines have above it is charged, or a page would cost more the more lines it has.
    baseline: f64,
    /// The extent and the number of the lines whose demerits are counted.
    line_extent: f64,
    lines: u32,
    /// The ways to break the paragraphs on the page that are not the first.
    choices: Chain<Choice>,
    /// The number of the lines from the start of the page to the end of the paragraph that the
    /// page starts in, known when the walk is behind the paragraph.
    tail: Option<u32>,
    /// The room that the floats on the page take, and the floats (items of the flow) that are on
    /// the page and that wait for a later page.
    float_space: f64,
    /// Previous notes waiting for placement, then the calls encountered on this page.
    notes: Chain<PendingNote>,
    required_notes: Chain<BoxRef>,
    footnote_area: crate::FootnoteArea,
    placed: Chain<usize>,
    deferred: Chain<usize>,
    /// The room of the header of a table that the page repeats (`used` has it).
    repeated: f64,
    /// The gap behind the content, at the end of the flow.
    end_margin: f64,
    /// The gaps behind the content, which are only part of the page if more content follows, and
    /// whether gaps are discarded, because nothing is in front of them on the page.
    pending: f64,
    leading: bool,
    /// The lowest place that a float beside the text on the page reaches, and the bottom of its
    /// margin box.
    reach: f64,
    margin_reach: f64,
    /// The floats beside the text in the formatting context that the walk is in, the width that it
    /// is laid out for, and the contexts around it.
    beside: Chain<PlacedFloat>,
    scope: Scope,
    frames: Chain<Frame>,
    /// What the page does because of the floats, if it is recorded.
    decisions: Chain<Beside>,
}

impl Label {
    /// The extent of the page up to the last box, line or float.
    fn extent(&self) -> f64 {
        self.used.max(self.reach)
    }

    /// The demerits of the lines above those of the first ways to break their paragraphs.
    fn excess(&self) -> f64 {
        (self.demerits - self.baseline).max(0.0)
    }

    /// Adds a box of the extent `own` that is one piece, with the notes of the `calls` in it.
    fn add_box(&mut self, own: f64, calls: &[crate::FootnoteCall], lists: &mut WalkLists) {
        // The edge of a box that has no padding and no border there is nothing that a
        // page has to have: the margin in front of it still is at the end of the page
        // if nothing else follows. (A negative margin is taken at once.)
        let pending = self.pending;
        self.used += if own == 0.0 && pending > 0.0 { 0.0 } else { std::mem::take(&mut self.pending) + own };
        self.leading = false;
        // the notes of the calls in the box are on the page that has it
        for call in calls {
            lists.notes.push(&mut self.notes, PendingNote::new(call.note));
            if call.policy != crate::FootnotePolicy::Auto {
                lists.required_notes.push(&mut self.required_notes, call.note);
            }
        }
    }
}

/// What listing a page that ends at a place did.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Emit {
    Go,
    /// The way is too full to end at a later place. The others may not be.
    Dropped,
    /// The page cannot go on behind this place for any way.
    Stop,
}

/// The labels that cost the least where the room that they use is the same.
fn prune(labels: &mut Vec<Label>, lists: &WalkLists) {
    if labels.len() <= 1 {
        return;
    }
    let same_room = |a: &Label, b: &Label| {
        let rounded = |x: f64| (x * 64.0).round() as i64;
        rounded(a.used) == rounded(b.used)
            && rounded(a.pending) == rounded(b.pending)
            && a.leading == b.leading
            && rounded(a.reach.max(a.used)) == rounded(b.reach.max(b.used))
            && rounded(a.margin_reach.max(a.used)) == rounded(b.margin_reach.max(b.used))
            && a.scope == b.scope
            && same_floats(&lists.beside, a.beside, b.beside, a.used)
            && same_frames(&lists.frames, &lists.beside, a.frames, b.frames)
            && a.tail == b.tail
            && rounded(a.float_space) == rounded(b.float_space)
            && lists.notes.equal(a.notes, b.notes)
            && lists.required_notes.equal(a.required_notes, b.required_notes)
            && lists.floats.equal(a.deferred, b.deferred)
    };
    // (the labels that are kept move to the front, in their order)
    let mut kept = 0;
    for index in 0..labels.len() {
        match (0..kept).find(|&other| same_room(&labels[other], &labels[index])) {
            Some(other) => {
                if labels[index].excess() < labels[other].excess() {
                    labels.swap(other, index);
                }
            }
            None => {
                labels.swap(kept, index);
                kept += 1;
            }
        }
    }
    labels.truncate(kept);
}

impl<'a> Kernel<'a> {
    /// A kernel for the problem, in the storage that the service lends it.
    pub fn new(problem: &'a Problem, service: &'a mut dyn LayoutService) -> Self {
        let items = &problem.items;
        let Workspace {
            mut tokens,
            mut choices,
            mut insertions,
            mut pending_notes,
            mut placed_notes,
            mut hoisted_of,
            contexts: mut found_contexts,
            mut float_lists,
            mut listed,
            mut walk_buffers,
            searches,
            plan,
            mut dips,
            mut page_breaks,
        } = service.take_workspace();
        tokens.clear();
        insertions.clear();
        pending_notes.clear();
        placed_notes.clear();
        hoisted_of.clear();
        contexts(items, &mut found_contexts);
        listed.clear();
        dips.clear();
        page_breaks.clear();
        // (the empty lists are the first: their numbers are `NONE`)
        choices.clear();
        float_lists.clear();
        tokens.intern(Position::Item(0));
        // (a fragment is a small part of its container, which there is a kernel for every height of)
        let breaks = if problem.fragment { &[] } else { items.as_slice() };
        for (item, &entry) in breaks.iter().enumerate() {
            // a break behind the last item is the end of the document
            if matches!(entry, Item::Break { .. }) && item + 1 < items.len() {
                tokens.intern(Position::Item(item + 1));
            }
        }
        tokens.intern(Position::Item(items.len()));
        let first = tokens.intern(problem.start);
        let first_waiting = &mut walk_buffers.lists.key_buffer;
        first_waiting.clear();
        if let Some(from) = problem.waiting {
            first_waiting.extend(
                (from..problem.start.item().min(items.len())).filter(|&item| matches!(items[item], Item::Float { .. })),
            );
        }
        let left_right_matter = problem.pages.left_right_differ
            || items.iter().any(|item| {
                matches!(
                    item,
                    Item::Break { kind: BreakKind::ForcedLeft | BreakKind::ForcedRight, level }
                        if *level == problem.level
                )
            });
        let mut kernel = Kernel {
            listed,
            walk_buffers,
            accepted_reach: 0.0,
            accepted_text: 0.0,
            searches,
            plan,
            problem,
            service,
            tokens,
            left_right_matter,
            first,
            first_carry: FloatList::NONE,
            insertions,
            pending_notes,
            placed_notes,
            hoisted_of,
            contexts: found_contexts,
            force_end: None,
            passed_breaks: 0,
            choices,
            float_lists,
            stats: WalkStats::default(),
            without_notes: None,
            first_call: None,
            dips,
            page_breaks,
        };
        let mut first_waiting = std::mem::take(&mut kernel.walk_buffers.lists.key_buffer);
        first_waiting.extend(problem.waiting_notes.iter().map(|&note| kernel.note_key(note)));
        kernel.first_carry = kernel.float_list(&first_waiting);
        kernel.walk_buffers.lists.key_buffer = first_waiting;
        kernel
    }

    /// Every place where a page can start or end that is known so far: the start and the end of
    /// the document, the breaks between items (of a fragment, the ones that a column was found to end
    /// at), and the cuts that have been asked for. In no particular order.
    pub fn tokens(&self) -> impl Iterator<Item = BreakToken> + use<> {
        (0..self.tokens.len() as u32).map(BreakToken)
    }

    pub fn position(&self, token: BreakToken) -> Position {
        self.tokens.position(token)
    }

    /// The token of a position, which is made if there is none yet.
    pub fn intern(&mut self, position: Position) -> BreakToken {
        self.tokens.intern(position)
    }

    pub fn token(&self, position: Position) -> Option<BreakToken> {
        self.tokens.token(position)
    }

    /// Whether the token is the end of the document.
    pub fn is_end(&self, token: BreakToken) -> bool {
        self.tokens.position(token) == Position::Item(self.problem.items.len())
    }

    pub fn first_page(&self) -> PageStart {
        PageStart {
            at: self.first,
            index: 0,
            carry: self.first_carry,
        }
    }

    /// Whether the page that `fill` is ends the document (or the content of a fragment): it ends at
    /// the end of the items and no float waits for a page.
    pub fn ends_document(&self, fill: &PageFill) -> bool {
        self.is_end(fill.end) && fill.carry == FloatList::NONE
    }

    /// The boxes and the places of the floats of a list.
    pub fn float_boxes(&self, list: FloatList) -> Vec<(BoxRef, FloatSide)> {
        self.float_boxes_of(list).collect()
    }

    /// Like [`float_boxes`](Self::float_boxes), one after the other.
    pub fn float_boxes_of(&self, list: FloatList) -> impl Iterator<Item = (BoxRef, FloatSide)> + '_ {
        self.float_lists.get(list.0).iter().filter_map(|&key| self.float_box(key))
    }

    /// The notes that wait in a list, and where they go on.
    pub(crate) fn pending_notes_of(&self, list: FloatList) -> impl Iterator<Item = PendingNote> + '_ {
        self.float_lists.get(list.0).iter().filter_map(|&key| self.pending_note(key))
    }

    #[cfg(test)]
    pub(crate) fn waiting_notes(&self, list: FloatList) -> Vec<(BoxRef, Position)> {
        self.pending_notes_of(list).map(|note| (note.note, note.start)).collect()
    }

    /// The first float in a list, by the number of its item in the flow.
    pub(crate) fn first_waiting_float(&self, list: FloatList) -> Option<usize> {
        self.float_lists.get(list.0).iter().copied().find(|&key| key < self.problem.items.len())
    }

    /// Whether a list has a float, and not only footnotes.
    pub(crate) fn has_floats(&self, list: FloatList) -> bool {
        let is_note = |key| matches!(self.insertion(key), Some(Insertion::PendingNote(_) | Insertion::Footnote(_)));
        self.float_lists.get(list.0).iter().any(|&key| !is_note(key))
    }

    /// The fragments of notes placed on a page, in document order.
    pub fn footnote_fragments(&self, list: FloatList) -> Vec<crate::FootnoteFragment> {
        self.footnotes_of(list).collect()
    }

    /// Like [`footnote_fragments`](Self::footnote_fragments), one after the other.
    pub(crate) fn footnotes_of(&self, list: FloatList) -> impl Iterator<Item = crate::FootnoteFragment> + '_ {
        self.float_lists.get(list.0).iter().filter_map(|&key| match self.insertion(key) {
            Some(Insertion::Footnote(fragment)) => Some(*fragment),
            _ => None,
        })
    }

    /// The ways to break paragraphs that the problem asks for.
    pub fn variants(&self) -> crate::Variants {
        self.problem.variants
    }

    /// What the walks of this kernel did so far ([`WalkStats`]).
    ///
    /// The counters are for instruments, not for the search: nothing in the crate reads them, and
    /// a solver that reads them can only report on the work it did, not change it.
    pub fn walk_stats(&self) -> WalkStats {
        self.stats
    }

    /// Whether the problem is a fragment of a container.
    pub fn is_fragment(&self) -> bool {
        self.problem.fragment
    }

    /// Whether nothing follows the page that starts here: the end of the document, or in the
    /// problem of a fragment of a container the end of the last page that there can be, or a
    /// forced break of the page level.
    pub fn is_final(&self, start: &PageStart) -> bool {
        // (floats that still wait at the end of the document get pages of their own)
        if self.is_end(start.at) {
            return start.carry == FloatList::NONE;
        }
        let problem = self.problem;
        if !problem.fragment || start.index == 0 {
            return false;
        }
        if problem.max_pages.is_some_and(|max| start.index >= max) {
            return true;
        }
        self.is_page_break(start.at)
    }

    /// Whether the place is behind a forced break of the page level that the columns of a container
    /// heed, in their own content or in a container in it. It ends a fragment.
    pub(crate) fn is_page_break(&self, at: BreakToken) -> bool {
        let problem = self.problem;
        match self.tokens.position(at) {
            Position::Item(item) if item > 0 => {
                matches!(problem.items[item - 1], Item::Break { kind, level } if problem.is_page_break(kind, level))
            }
            Position::InContainer { .. } => self.page_breaks.contains(&at),
            _ => false,
        }
    }

    /// The kind of the page with the number `index`.
    pub fn kind(&self, index: usize) -> PageKind {
        self.problem.pages.kind(index)
    }

    /// What a search has to tell apart about a page: the place where it starts and its kind.
    /// Left and right pages are the same if nothing depends on which one they are. If the number
    /// of pages is limited, the number of the page is part of it (see [`Kernel::slot`]).
    pub fn state(&self, start: &PageStart) -> (BreakToken, PageKind) {
        let kind = self.problem.pages.kind(start.index);
        if kind != PageKind::First && !self.left_right_matter {
            (start.at, PageKind::Right)
        } else {
            (start.at, kind)
        }
    }

    /// What else a search has to tell apart about a page: its number, if the number of pages is
    /// limited (the pages that are left depend on it), else nothing.
    pub fn slot(&self, start: &PageStart) -> u64 {
        let number = if self.problem.max_pages.is_some() { start.index } else { 0 };
        // (the floats that wait are what the pages that follow depend on)
        ((number as u64) << 32) | start.carry.0 as u64
    }

    /// How many floats and notes wait at the start of a page, from its [`slot`](Self::slot).
    pub fn waiting_in(&self, slot: u64) -> usize {
        self.float_lists.get((slot & 0xffff_ffff) as u32).len()
    }

    /// With the same body position and queue length, advancing the head note advances the graph.
    pub(crate) fn note_progress(&self, slot: u64) -> (usize, u64) {
        self.float_lists.get((slot & 0xffff_ffff) as u32).iter()
            .find_map(|&key| self.pending_note(key))
            .map_or((0, 0), |note| note.start.order())
    }

    /// The floats of a list: the numbers of their items in the flow.
    pub fn floats(&self, list: FloatList) -> &[usize] {
        self.float_lists.get(list.0)
    }

    fn float_list(&mut self, items: &[usize]) -> FloatList {
        FloatList(self.float_lists.number(items))
    }

    /// The page after `fill`, or `None` at the end of the document.
    ///
    /// A break to a left or a right page leaves a page empty if the next page would be of the
    /// other kind: the number of the next page is one higher then.
    /// https://www.w3.org/TR/css-break-3/#forced-breaks
    pub fn next_page(&self, start: &PageStart, fill: &PageFill) -> Option<PageStart> {
        if self.is_end(fill.end) && fill.carry == FloatList::NONE {
            return None;
        }
        let mut index = start.index + 1;
        let wanted = match fill.end_kind {
            BreakKind::ForcedLeft => Some(PageKind::Left),
            BreakKind::ForcedRight => Some(PageKind::Right),
            _ => None,
        };
        if wanted.is_some_and(|wanted| self.problem.pages.kind(index) != wanted) {
            index += 1;
        }
        Some(PageStart {
            at: fill.end,
            index,
            carry: fill.carry,
        })
    }

    /// Every page that can start at `start`, by growing fill. Stops at the first item that does
    /// not fit, and at a forced break.
    ///
    /// All rules of fragmentation are in this function:
    ///
    /// - gaps at the start and the end of a page are discarded, except after a forced break
    ///   and at the start of the document;
    /// - the lines of a paragraph on the page are counted against `orphans` and `widows`;
    /// - an unbreakable item that is taller than the page gets a page of its own and overflows
    ///   it, so that the content after it is not lost (the first fill, which is the only one
    ///   that can overflow: later ones are not listed);
    /// - a container is asked for the fragment that fits in what is left of the page, and the
    ///   page can end inside it where that fragment does (the last page of a limited number has the
    ///   whole rest of it).
    ///
    /// The pages are in the storage of the kernel, until the next walk.
    pub fn candidates(&mut self, start: &PageStart) -> &[PageFill] {
        self.walk(start, false);
        &self.listed.pages
    }

    /// Lists the pages that can start at `start` if there are no notes ([`listed`](Self::listed)), and
    /// returns whether every page with notes is one of them: whatever notes wait at the place, a page
    /// of [`candidates`](Self::candidates) then ends where one of these pages ends, with the same
    /// floats waiting, and that page breaks no rule of the body that the page with notes keeps. (A page
    /// of notes alone has no body, and ends where it starts.)
    ///
    /// Notes only take room from the page, so this is what leaving them out does, except for:
    ///
    /// - a container, which is asked for shorter fragments to make room for the notes that it calls for and the ones
    ///   that are called for in front of it;
    /// - a page that starts with the rest of a note. It has no end before there is room for more of
    ///   the note, and the walk goes on until there is an end, also over content that does not fit.
    ///   If there is no room at the first place where the page can end, there is none at a later one,
    ///   unless the content gets shorter again ([`dip`](Self::dip)).
    ///
    /// Then `false` is returned.
    pub(crate) fn candidates_without_notes(&mut self, start: &PageStart) -> bool {
        self.without_notes = Some(WithoutNotes::default());
        self.walk(start, false);
        self.without_notes.take().is_some_and(|walk| !walk.incomplete)
    }

    /// The walk that leaves the notes out does not list all pages.
    fn incomplete(&mut self) {
        if let Some(walk) = &mut self.without_notes {
            walk.incomplete = true;
        }
    }

    /// The most that the content of a page of the width `inline` can get shorter from one place
    /// where the page can end to a later one: by negative margins that are more than the boxes
    /// between them (the lines of paragraphs are not counted).
    fn dip(&mut self, inline: f32) -> f64 {
        let width = inline.to_bits();
        if let Some(&(_, dip)) = self.dips.iter().find(|&&(known, _)| known == width) {
            return dip;
        }
        let (mut fall, mut dip) = (0.0f64, 0.0f64);
        for item in &self.problem.items {
            let extent = match *item {
                Item::Box { node } | Item::Gap { node } => self.service.extent(node, inline),
                Item::Container { node, .. } => self.service.kept_whole(node, Scope { root: None, inline }).unwrap_or(0.0),
                _ => continue,
            };
            fall = (fall - extent).max(0.0);
            dip = dip.max(fall);
        }
        // (a box beside a float is laid out for another width, where its margins can be others)
        if dip > 0.0 && self.has_floats_beside() {
            dip = f64::INFINITY;
        }
        self.dips.push((width, dip));
        dip
    }

    /// Whether the flow calls for notes.
    pub(crate) fn has_notes(&mut self) -> bool {
        let problem = self.problem;
        let scope = Scope { root: None, inline: problem.pages.spec(Position::Item(0), PageKind::First).inline_size };
        problem.items.iter().enumerate().any(|(index, item)| match *item {
            Item::Paragraph { id, .. } => !self.service.footnote_calls(id, None, None).is_empty(),
            Item::Box { .. } => !self.service.box_footnote_calls(index).is_empty(),
            Item::Container { node, .. } => self.service.container_calls_footnotes(node, None, scope),
            _ => false,
        })
    }

    pub(crate) fn left_right_matter(&self) -> bool {
        self.left_right_matter
    }

    /// The number of pages there can be, if it is limited.
    pub(crate) fn page_limit(&self) -> Option<usize> {
        self.problem.max_pages
    }

    /// At least how many pages every pagination has, where their number is limited: a number up to the
    /// limit.
    ///
    /// A pagination has as many pages as there can be, unless it gets to the end of the content (or to
    /// the forced break that ends the fragment) on fewer. It then has all the content in front of that,
    /// and no page has more of it than its height, if there is a break in everything that is higher. So the
    /// height of the content says how many pages it takes at least. Only what is as high on any page
    /// counts:
    ///
    /// - a margin can be discarded at a break, so it counts if it is negative;
    /// - a paragraph with other ways to be broken does not count, the one that the pages start in does not
    ///   (its lines need not be those of the whole paragraph), and a container does not;
    /// - nothing counts from the first float beside the text on, as the text can be beside it, from the
    ///   first content on that is higher than a page and has no break in it, and behind a break to a left or
    ///   a right page, which can leave out a page.
    pub(crate) fn least_pages(&mut self) -> usize {
        let problem = self.problem;
        let (Some(most), Some(spec)) = (problem.max_pages, problem.pages.uniform_spec()) else { return 1 };
        let (first, starts_inside) = match problem.start {
            Position::Item(item) => (item, false),
            Position::InParagraph { item, .. } | Position::InContainer { item, .. } => (item, true),
        };
        let mut content = Content::new(spec.block_size, most);
        for (item, entry) in problem.items.iter().enumerate().skip(first) {
            let goes_on = match *entry {
                Item::Box { node } => {
                    content.add(self.service.extent(node, spec.inline_size));
                    true
                }
                Item::Gap { node } => {
                    content.add(self.service.extent(node, spec.inline_size).min(0.0));
                    true
                }
                Item::Container { .. } if starts_inside && item == first => content.fits(),
                Item::Container { node, .. } => match self.service.kept_whole(node, Scope { root: None, inline: spec.inline_size }) {
                    Some(extent) => {
                        content.add(extent);
                        true
                    }
                    None => content.fits(),
                },
                Item::Paragraph { .. } if starts_inside && item == first => content.fits(),
                Item::Paragraph { id, .. } if problem.variants.extra > 0 && self.service.has_variants(id) => content.fits(),
                Item::Paragraph { id, .. } => {
                    let lines = self.service.lines(id, None, spec.inline_size, &[]);
                    lines.iter().enumerate().all(|(number, line)| {
                        let goes_on = number == 0 || content.can_end();
                        content.add(line.extent);
                        goes_on
                    })
                }
                Item::Break { kind, level } => {
                    let sided = matches!(problem.kind_of(kind, level), BreakKind::ForcedLeft | BreakKind::ForcedRight);
                    content.can_end() && !sided && !problem.ends_fragment(kind, level)
                }
                // (they only matter beside a float, and a float of the page is not in the flow)
                Item::Enter { .. } | Item::Leave | Item::Clear { .. } | Item::Contain | Item::Float { .. } => true,
                Item::FloatStart { .. } | Item::FloatEnd | Item::Floats { .. } => false,
            };
            if !goes_on {
                break;
            }
        }
        content.pages
    }

    /// The floats of a list without the notes, and the number of the notes that have not started.
    pub(crate) fn split_waiting(&mut self, list: FloatList) -> (FloatList, usize) {
        if list == FloatList::NONE {
            return (list, 0);
        }
        let mut floats = std::mem::take(&mut self.walk_buffers.lists.key_buffer);
        floats.clear();
        let mut unstarted = 0;
        for &key in self.float_lists.get(list.0) {
            match self.pending_note(key) {
                Some(note) => unstarted += usize::from(!note.is_continuation()),
                None => floats.push(key),
            }
        }
        let list = self.float_list(&floats);
        self.walk_buffers.lists.key_buffer = floats;
        (list, unstarted)
    }

    /// The pages that the last walk listed ([`candidates`](Self::candidates)).
    pub fn listed(&self) -> &[PageFill] {
        &self.listed.pages
    }

    /// The buffers of a search of type `T` that the kernel keeps (new ones if it has none): a
    /// solver takes them for a search and gives them back ([`return_search`](Self::return_search)).
    pub fn take_search<T: Default + 'static>(&mut self) -> Box<dyn Any> {
        match self.searches.iter().position(|search| search.is::<T>()) {
            Some(index) => self.searches.swap_remove(index),
            None => Box::new(T::default()),
        }
    }

    pub fn return_search(&mut self, search: Box<dyn Any>) {
        self.searches.push(search);
    }

    /// The page that starts at `start` and ends in the paragraph `item` at the cut `to`, which can
    /// be any place where the paragraph can be broken. [`candidates`](Self::candidates) lists
    /// the pages that end where a line of the paragraph ends as the layout service breaks it for
    /// the page; this is the page that a solver gets that wants to break the paragraph somewhere
    /// else. The service breaks the part of the paragraph that is on the page to end at the cut
    /// ([`LayoutService::lines_to`]), and the end of the page is the cut as the service makes it
    /// (`fill.end`), which is not necessarily `to`.
    ///
    /// `None` if the page is not possible: its content does not fit on it, or `item` is not a
    /// paragraph at or after the start, or it is on a page of its own further on.
    pub fn fill_at(&mut self, start: &PageStart, item: usize, to: Cut) -> Option<PageFill> {
        if !matches!(self.problem.items.get(item), Some(Item::Paragraph { .. })) {
            return None;
        }
        self.force_end = Some((item, to));
        self.walk(start, false);
        self.force_end = None;
        self.listed.pages.last().copied().filter(|fill| {
            matches!(self.tokens.position(fill.end), Position::InParagraph { item: found, .. } if found == item)
        })
    }

    /// The fragments of containers that are on the page that starts at `start` and ends at `end`,
    /// in order. They were asked of the layout service when the page was listed, and the same
    /// arguments give the same fragments.
    pub fn fragments(&mut self, start: &PageStart, end: BreakToken) -> &[PageFragment] {
        self.walk(start, true);
        match self.listed.pages.iter().position(|fill| fill.end == end) {
            Some(index) => self.listed.fragments.get(index),
            None => &[],
        }
    }

    /// Whether there are floats beside the text in the document.
    pub(crate) fn has_floats_beside(&self) -> bool {
        self.problem.items.iter().any(|item| matches!(item, Item::FloatStart { .. } | Item::Floats { .. }))
    }

    /// Whether there are containers in the document.
    pub(crate) fn has_containers(&self) -> bool {
        self.problem.items.iter().any(|item| matches!(item, Item::Container { .. }))
    }

    /// What the page `fill`, which starts at `start`, does because of the floats beside its text: the
    /// room that its paragraphs are broken for and the boxes that it moves below the floats. The items
    /// are in order.
    pub fn beside(&mut self, start: &PageStart, fill: &PageFill) -> &[Beside] {
        self.walk(start, true);
        let found = self.listed.pages.iter().position(|page| page.end == fill.end && page.choices == fill.choices);
        found.map_or(&[], |index| self.listed.beside.get(index))
    }

    /// The pages that can start at `start`, and with `record` the fragments of the containers
    /// that are on each.
    ///
    /// A page that chooses among ways to break paragraphs ([`Problem::variants`]) is walked with
    /// a label for every way that its content so far has, which are as many as the rooms that
    /// they use: a page is listed for every one of them.
    fn walk(&mut self, start: &PageStart, record: bool) {
        self.stats.walks += 1;
        self.passed_breaks = 0;
        let mut fills = std::mem::take(&mut self.listed);
        fills.clear();
        let mut buffers = std::mem::take(&mut self.walk_buffers);
        self.walk_body_in(start, record, &mut buffers, &mut fills);
        self.walk_notes(start, record, &mut buffers.lists, &mut fills);
        self.walk_buffers = buffers;
        self.listed = fills;
    }

    /// Whether the page with this number takes all that is left of the content: no other can follow it.
    fn takes_rest(&self, index: usize) -> bool {
        !self.problem.fragment && self.problem.max_pages.is_some_and(|max| index + 1 >= max)
    }

    /// Adds the page of the notes that wait, where the body has no page that takes them.
    fn walk_notes(&mut self, start: &PageStart, record: bool, lists: &mut WalkLists, fills: &mut Fills) {
        // (at the end of the text there can be a page of the floats that wait, too, but no page follows the last one)
        let only_way = !self.is_end(start.at) || self.takes_rest(start.index);
        if self.force_end.is_some() || (only_way && !fills.pages.is_empty()) {
            return;
        }
        let carried = self.floats(start.carry);
        let WalkLists { note_buffer: notes, placed_buffer: placed, carry_buffer: waiting, .. } = lists;
        notes.clear();
        notes.extend(carried.iter().filter_map(|&key| self.pending_note(key)));
        // Drain notes after the body. An active continuation may take a page of its own
        // earlier only when no body page can advance it.
        if notes.first().is_none_or(|note| !self.is_end(start.at) && !note.is_continuation()) {
            return;
        }
        let position = self.position(start.at);
        let kind = self.kind(start.index);
        let spec = self.problem.pages.spec(position, kind);
        let area = self.problem.pages.footnote_area(position, kind, spec);
        placed.clear();
        waiting.clear();
        waiting.extend(carried.iter().copied().filter(|&key| self.pending_note(key).is_none()));
        let how = if self.takes_rest(start.index) { Notes::All } else { Notes::Alone };
        let notes = self.fill_notes(notes, area, f64::from(spec.block_size), how, true, placed, waiting);
        let mut page = self.float_page(&[], spec, kind, start.at, false);
        page.used = notes.used as f32;
        page.floats_used = page.used;
        page.overflow = page.used > spec.block_size;
        page.footnote_policy_violations = u32::from(notes.above_limit);
        page.footnote_start_delay = notes.start_delay;
        page.footnote_penalty = notes.splits;
        page.placed = self.float_list(placed);
        page.carry = self.float_list(waiting);
        fills.push(page, record, &[], None, &[]);
    }

    fn walk_body_in(&mut self, start: &PageStart, record: bool, buffers: &mut WalkBuffers, fills: &mut Fills) {
        let problem = self.problem;
        let items = &problem.items;
        let position = self.tokens.position(start.at);
        let page_kind = problem.pages.kind(start.index);
        let spec = problem.pages.spec(position, page_kind);
        // (a page that ends at a cut that was asked for is listed for the first way only)
        let variants = if self.force_end.is_some() { crate::Variants::default() } else { problem.variants };
        // The last page that there can be takes the rest of the content, whatever breaks it has,
        // unless it is the last page of a fragment of a container.
        let last_page = problem.max_pages.is_some_and(|max| start.index + 1 >= max);
        let (take_rest, ends_fragment) = (self.takes_rest(start.index), last_page && problem.fragment);

        let (mut item, mut cut, keep_gaps) = match position {
            Position::Item(item) => {
                let after_forced = item > 0
                    && matches!(items[item - 1], Item::Break { kind, level } if problem.kind_of(kind, level).is_forced());
                (item, None, item == 0 || after_forced)
            }
            Position::InParagraph { item, cut } => (item, Some(cut), false),
            Position::InContainer { item, .. } => (item, None, false),
        };
        let mut container_from = match position {
            Position::InContainer { cut, .. } => Some(cut),
            _ => None,
        };
        let start_paragraph = match (position, items.get(item)) {
            (Position::InParagraph { .. }, Some(&Item::Paragraph { widows, .. })) => {
                Some(StartParagraph { item, widows })
            }
            _ => None,
        };

        // The content of the page up to the last box or line, for every way to break the
        // paragraphs on it, and the gaps after it, which are only part of the page if more content
        // follows.
        // The floats that wait for a page are shown at the top of this one, as far as they leave
        // room for text. A page of floats (which has no text, and ends where it starts) is a way
        // to go on, too; where nothing fits next to them, and at the end of the document, it is the
        // only one.
        let WalkBuffers { labels, ways, behind, lists, on_page } = buffers;
        lists.clear();
        let mut first_label = Label {
            shown: None,
            footnote_area: problem.pages.footnote_area(position, page_kind, spec),
            leading: !keep_gaps,
            scope: Scope { root: None, inline: spec.inline_size },
            ..Label::default()
        };
        // the header of a table that the page goes on in is repeated at its top (also where the
        // page starts inside of a row that is split over pages)
        let first_item = match position {
            Position::Item(item) | Position::InContainer { item, .. } => Some(item),
            Position::InParagraph { .. } => None,
        };
        if let Some(first_item) = first_item {
            for repeat in problem.repeats.iter().filter(|repeat| !repeat.footer && repeat.from < first_item && first_item < repeat.to) {
                let extent = self.service.extent(repeat.node, spec.inline_size);
                // (a header of more than a quarter of the page is not repeated, CSS Tables 3, 6.2)
                if extent * 4.0 > f64::from(spec.block_size) {
                    continue;
                }
                first_label.used += extent;
                first_label.repeated += extent;
            }
        }
        if start.carry != FloatList::NONE {
            // (the keys of the notes that wait, and the floats)
            let (notes, carried) = (&mut lists.key_buffer, &mut lists.carry_buffer);
            notes.clear();
            carried.clear();
            for &key in self.floats(start.carry).iter() {
                match self.pending_note(key) {
                    Some(note) => {
                        notes.push(key);
                        lists.notes.push(&mut first_label.notes, note);
                    }
                    None => carried.push(key),
                }
            }
            let at_end = item >= items.len();
            let fraction = if take_rest {
                f64::INFINITY
            } else if at_end {
                0.0
            } else {
                f64::from(problem.float_fraction)
            };
            self.place_carried(carried, spec, fraction, &mut first_label, &mut lists.floats);
            // A page dedicated to floats cannot interrupt a footnote continuation. (The last page has the floats and
            // the notes.)
            let continuation = !take_rest && lists.notes.first(first_label.notes).is_some_and(|note| note.is_continuation());
            if self.force_end.is_none() && (!take_rest || at_end) && !carried.is_empty() && !continuation {
                let mut page = self.float_page(carried, spec, page_kind, start.at, take_rest);
                let waiting = &mut lists.placed_buffer;
                waiting.clear();
                waiting.extend_from_slice(&self.floats(page.carry));
                if take_rest && !notes.is_empty() {
                    let notes: Vec<PendingNote> = notes.iter().filter_map(|&key| self.pending_note(key)).collect();
                    let mut placed = self.floats(page.placed).to_vec();
                    let room = f64::from(spec.block_size - page.used);
                    let area = first_label.footnote_area;
                    let filled = self.fill_notes(&notes, area, room, Notes::All, true, &mut placed, waiting);
                    page.used += filled.used as f32;
                    page.floats_used = page.used;
                    page.overflow = page.used > spec.block_size;
                    page.footnote_policy_violations = u32::from(filled.above_limit);
                    page.placed = self.float_list(&placed);
                } else {
                    waiting.extend_from_slice(notes);
                    page.footnote_start_delay = notes.len() as u32;
                }
                page.carry = self.float_list(waiting);
                fills.push(page, record, &[], None, &[]);
            }
            // (with notes that wait, the page goes on without the floats)
            let notes = !first_label.notes.is_empty() || self.without_notes.is_some();
            if at_end || (first_label.placed.is_empty() && !notes) {
                return;
            }
        }
        // the floats and the formatting contexts that the page starts inside of go on at its top
        for index in 0..self.contexts.len() {
            let (from, to) = self.contexts[index];
            if from < item && item <= to {
                self.enter(from, record, &mut first_label, lists);
            }
        }
        labels.clear();
        labels.push(first_label);
        let mut first = true;
        // the fragments of containers on the page, and what they broke inside
        on_page.clear();
        let (mut broken_orphans, mut broken_widows) = (false, false);
        let mut footnotes = FootnoteCost::default();

        while item < items.len() {
            if item == problem.blank_from {
                for label in labels.iter_mut() {
                    label.shown = Some(label.used);
                }
            }
            match items[item] {
                Item::Box { node } => {
                    let calls = match self.without_notes {
                        Some(_) => vec![],
                        None => self.service.box_footnote_calls(item),
                    };
                    for label in labels.iter_mut() {
                        let own = self.extent_in(label.scope, node);
                        label.add_box(own, &calls, lists);
                    }
                    item += 1;
                }
                // a container that no page can end in is a box
                Item::Container { node, .. } if container_from.is_none() && self.kept_whole(node, labels, lists) => {
                    let calls = match self.without_notes {
                        Some(_) => vec![],
                        None => self.service.container_footnote_calls(node, None, None, labels[0].scope),
                    };
                    for (index, label) in labels.iter_mut().enumerate() {
                        label.add_box(lists.extents[index], &calls, lists);
                    }
                    item += 1;
                }
                Item::Gap { node } => {
                    for label in labels.iter_mut().filter(|label| !label.leading) {
                        label.pending += self.extent_in(label.scope, node);
                    }
                    item += 1;
                }
                Item::FloatStart { .. } | Item::Enter { .. } | Item::Clear { .. } => {
                    for label in labels.iter_mut() {
                        self.enter(item, record, label, lists);
                    }
                    item += 1;
                }
                Item::FloatEnd => {
                    for label in labels.iter_mut() {
                        let Some(frame) = lists.frames.pop(&mut label.frames) else { continue };
                        let bottom = label.used + label.pending;
                        label.reach = label.reach.max(label.used);
                        label.margin_reach = label.margin_reach.max(bottom);
                        label.used = frame.used;
                        label.pending = frame.pending;
                        label.leading = frame.leading;
                        label.scope = frame.scope;
                        label.beside = frame.floats;
                        if let Some(float) = frame.float {
                            lists.beside.push(&mut label.beside, PlacedFloat { bottom, ..float });
                        }
                    }
                    item += 1;
                }
                Item::Leave => {
                    for label in labels.iter_mut() {
                        if let Some(frame) = lists.frames.pop(&mut label.frames) {
                            label.scope = frame.scope;
                            label.beside = frame.floats;
                        }
                    }
                    item += 1;
                }
                Item::Floats { node } => {
                    for label in labels.iter_mut() {
                        for float in self.service.floats_in(label.scope, node) {
                            let float = PlacedFloat { top: float.top + label.used, bottom: float.bottom + label.used, ..float };
                            label.reach = label.reach.max(float.bottom);
                            label.margin_reach = label.margin_reach.max(float.bottom);
                            lists.beside.push(&mut label.beside, float);
                        }
                    }
                    item += 1;
                }
                Item::Contain => {
                    for label in labels.iter_mut() {
                        let bottom = lists.beside.rev(label.beside).map(|float| float.bottom).fold(f64::NEG_INFINITY, f64::max);
                        if bottom > label.used + label.pending {
                            label.used = bottom;
                            label.pending = 0.0;
                            label.leading = false;
                        }
                    }
                    item += 1;
                }
                Item::Break { kind, level } => {
                    let (kind, unwanted) = match problem.kind_of(kind, level) {
                        BreakKind::Unwanted => (BreakKind::Allowed, true),
                        kind => (kind, false),
                    };
                    item += 1;
                    if take_rest && item < items.len() && kind.is_forced() {
                        self.passed_breaks += 1;
                    }
                    if item < items.len() && !take_rest {
                        let token = self.tokens.intern(Position::Item(item));
                        let legal = Legal { orphans: broken_orphans || unwanted, widows: broken_widows, footnotes, ..Legal::new(kind, None) };
                        let found = Found { token, legal, widows: false, spec, kind: page_kind, index: start.index };
                        let mut stop = false;
                        labels.retain(|label| {
                            match self.emit(record, &found, label, 0.0, None, start_paragraph, &mut first, (on_page, None), fills, lists) {
                                Emit::Go => true,
                                Emit::Dropped => false,
                                Emit::Stop => {
                                    stop = true;
                                    true
                                }
                            }
                        });
                        if stop || labels.is_empty() {
                            return;
                        }
                    }
                }
                Item::Float { node, .. } => {
                    // The float goes on this page if it fits next to the text that the page has
                    // so far, in the part of the page that floats may take, and if no float that
                    // came before it waits (floats keep their order). Else it waits for a later
                    // page.
                    let extent = self.service.float_extent(node, spec.inline_size);
                    let room = f64::from(spec.block_size);
                    let cap = room * f64::from(problem.float_fraction);
                    for label in labels.iter_mut() {
                        // (the last page that there can be takes all that is left)
                        let fits = take_rest
                            || (label.deferred.is_empty()
                                && label.float_space + extent <= cap
                                && label.extent() + label.float_space + extent <= room);
                        if fits {
                            label.float_space += extent;
                            lists.floats.push(&mut label.placed, item);
                        } else {
                            lists.floats.push(&mut label.deferred, item);
                        }
                    }
                    item += 1;
                }
                Item::Paragraph {
                    id,
                    orphans,
                    widows: widows_wanted,
                    avoid_inside,
                } => {
                    // (the paragraph that the page is to end in, at a cut that the service may not
                    // have among the ends of its lines)
                    let forced_end = self.force_end.filter(|&(forced, _)| forced == item).map(|(_, to)| to);
                    let from_cut = cut.take();
                    let paragraph_calls = if from_cut.is_none() && self.without_notes.is_none() {
                        self.service.footnote_calls(id, None, None)
                    } else {
                        vec![]
                    };
                    let block_calls = paragraph_calls.iter()
                        .filter(|call| call.policy == crate::FootnotePolicy::Block).count() as u32;
                    let count_demerits = variants.extra > 0;
                    let in_start = start_paragraph.is_some_and(|start| start.item == item);
                    let end_kind = if avoid_inside {
                        BreakKind::Avoid
                    } else {
                        BreakKind::Allowed
                    };
                    behind.clear();
                    // the ways to break the paragraph on this page, with their numbers in the list
                    // that the service has, and what they were asked for: they are the same for the
                    // labels that have the same room
                    ways.clear();
                    let mut asked: Option<Scope> = None;
                    let mut whole = None;
                    for label in labels.iter() {
                        let scope = label.scope;
                        let room = &mut lists.beside_buffer;
                        room.clear();
                        if !label.beside.is_empty() {
                            let top = label.used + label.pending;
                            lists.beside.extend_into(label.beside, room);
                            room.retain(|float| float.bottom > top);
                            for float in room.iter_mut() {
                                float.top -= top;
                                float.bottom -= top;
                            }
                        }
                        if asked != Some(scope) || lists.asked_buffer != *room {
                            ways.clear();
                            match forced_end {
                                Some(to) => ways.push((0, match scope.root {
                                    None => self.service.lines_to(id, from_cut, to, scope.inline, room),
                                    Some(root) => self.service.lines_to_in(root, id, from_cut, to, scope.inline, room),
                                })),
                                None if variants.extra == 0 => ways.push((0, self.lines_of(scope, id, from_cut, room))),
                                None => ways.extend(
                                    match scope.root {
                                        None => self.service.variants(id, from_cut, scope.inline, room, variants.extra),
                                        Some(root) => self.service.variants_in(root, id, from_cut, scope.inline, room, variants.extra),
                                    }
                                    .into_iter()
                                    .enumerate()
                                    .filter(|(number, lines)| {
                                        *number == 0 || lines.iter().all(|line| line.badness <= variants.tolerance)
                                    }),
                                ),
                            }
                            // Look past a requested cut when checking whether the paragraph can move intact.
                            whole = (block_calls > 0 && forced_end.is_some()).then(|| self.lines_of(scope, id, None, room));
                            asked = Some(scope);
                            lists.asked_buffer.clear();
                            lists.asked_buffer.extend_from_slice(room);
                        }
                        let mut label = *label;
                        if record {
                            for &float in lists.beside_buffer.iter() {
                                lists.decisions.push(&mut label.decisions, Beside { item, scope, float: Some(float), inline: None, gap: None, no_room: false });
                            }
                        }
                        let label = &label;
                        for (way, lines) in ways.iter() {
                            self.stats.labels += 1;
                            let mut here = *label;
                            if *way > 0 {
                                lists.choices.push(&mut here.choices, Choice { item, variant: *way });
                            }
                            let mut ahead = std::mem::take(&mut here.pending);
                            here.leading = false;
                            let mut alive = true;
                            let mut line_start = from_cut;
                            let mut blocks_after = 0;
                            if block_calls > 0 {
                                let paragraph = whole.as_deref().unwrap_or(lines);
                                let room = f64::from(spec.block_size) - paragraph.iter().map(|line| line.extent).sum::<f64>();
                                let here_room = room - here.used - here.float_space - ahead;
                                if self.block_calls_fit(&paragraph_calls, Chain::default(), here.footnote_area, room, lists)
                                    && !self.block_calls_fit(&paragraph_calls, here.notes, here.footnote_area, here_room, lists)
                                {
                                    blocks_after = block_calls;
                                }
                            }
                            for (number, line) in lines.iter().enumerate() {
                                here.used += ahead + line.extent;
                                let calls = match self.without_notes {
                                    Some(_) => vec![],
                                    None => self.service.footnote_calls(id, line_start, Some(line.end)),
                                };
                                for call in calls {
                                    lists.notes.push(&mut here.notes, PendingNote::new(call.note));
                                    if call.policy != crate::FootnotePolicy::Auto {
                                        lists.required_notes.push(&mut here.required_notes, call.note);
                                    }
                                    if call.policy == crate::FootnotePolicy::Block {
                                        blocks_after = blocks_after.saturating_sub(1);
                                    }
                                }
                                line_start = Some(line.end);
                                ahead = 0.0;
                                if count_demerits {
                                    here.demerits += line.demerits;
                                    here.baseline += ways[0].1.get(number).map_or(0.0, |first| first.demerits);
                                    here.line_extent += line.extent;
                                    here.lines += 1;
                                }
                                if number + 1 < lines.len() && !take_rest {
                                    let lines_on_page = number as u32 + 1;
                                    let token = self.tokens.intern(Position::InParagraph {
                                        item,
                                        cut: line.end,
                                    });
                                    let legal = Legal {
                                        orphans: broken_orphans,
                                        widows: broken_widows,
                                        blocks_cut: blocks_after,
                                        footnotes,
                                        ..Legal::new(end_kind, Some((lines_on_page, orphans))).after(line)
                                    };
                                    // The lines that the next fragment of the container starts with
                                    // are the rest of the paragraph.
                                    let widows = ends_fragment
                                        && ((lines.len() - lines_on_page as usize) as u32) < widows_wanted;
                                    let found = Found { token, legal, widows, spec, kind: page_kind, index: start.index };
                                    let on_this_page = in_start.then_some(lines_on_page);
                                    match self.emit(
                                        record,
                                        &found,
                                        &here,
                                        0.0,
                                        on_this_page,
                                        start_paragraph,
                                        &mut first,
                                        (on_page, None),
                                        fills,
                                        lists,
                                    ) {
                                        Emit::Go => {}
                                        // (the way is too full for the rest of the paragraph)
                                        Emit::Dropped | Emit::Stop => {
                                            alive = false;
                                            break;
                                        }
                                    }
                                }
                            }
                            if !alive {
                                continue;
                            }
                            if forced_end.is_some() {
                                // the page ends at the cut: the end of the last of the lines
                                if let Some(last) = lines.last() {
                                    let lines_on_page = lines.len() as u32;
                                    let token = self.tokens.intern(Position::InParagraph { item, cut: last.end });
                                    let legal = Legal {
                                        orphans: broken_orphans,
                                        widows: broken_widows,
                                        blocks_cut: blocks_after,
                                        footnotes,
                                        ..Legal::new(end_kind, Some((lines_on_page, orphans))).after(last)
                                    };
                                    let found = Found { token, legal, widows: false, spec, kind: page_kind, index: start.index };
                                    let on_this_page = in_start.then_some(lines_on_page);
                                    self.emit(
                                        record,
                                        &found,
                                        &here,
                                        0.0,
                                        on_this_page,
                                        start_paragraph,
                                        &mut first,
                                        (on_page, None),
                                        fills,
                                        lists,
                                    );
                                }
                                return;
                            }
                            if in_start {
                                here.tail = Some(lines.len() as u32);
                            }
                            behind.push(here);
                        }
                    }
                    // (of the ways that use the same room, the one with the least demerits)
                    prune(behind, lists);
                    // (copied rather than swapped: each buffer keeps its part, and the room that
                    // it needs for it)
                    labels.clear();
                    labels.extend_from_slice(behind);
                    if labels.is_empty() {
                        return;
                    }
                    item += 1;
                }
                Item::Container { node, avoid_inside } => {
                    if self.without_notes.is_some() && self.calls_up_to(item, spec.inline_size) {
                        self.incomplete();
                        return;
                    }
                    // The room that a container has depends on what is in front of it, so the
                    // ways to break the paragraphs in front of it are narrowed to the one with the
                    // least demerits.
                    let best = labels
                        .iter()
                        .min_by(|left, right| left.excess().total_cmp(&right.excess()))
                        .copied()
                        .expect("a page has a way to break its paragraphs");
                    labels.clear();
                    labels.push(best);
                    let used = labels[0].used;
                    let pending = std::mem::take(&mut labels[0].pending);
                    labels[0].leading = false;
                    let from = container_from.take();
                    let scope = labels[0].scope;
                    // (behind a row of a table are its footer rows, or a copy of them)
                    let footer = self.footer_room(item, spec);
                    let available = f64::from(spec.block_size) - used - labels[0].float_space - pending - footer;
                    let fresh = f64::from(problem.fresh.unwrap_or(spec.block_size)) - labels[0].repeated - footer;
                    let room = Room {
                        available,
                        fresh: fresh.max(available),
                        last: take_rest,
                        page_breaks: problem.level == BreakLevel::Page || problem.page_breaks,
                    };
                    let mut groups: Vec<(Room, Rc<[crate::Fragment]>)> = vec![(room, self.service.fragment(node, from, scope, room))];
                    // The rest of the container can have room where what no break separates from it has none (the
                    // bottom edge of the box around it). The page is offered an end inside of it, too.
                    let tail = self.tail(item, &labels[0], lists);
                    let has_no_room = |fragment: &crate::Fragment| fragment.end.is_none() && fragment.used + tail > available + 1.0e-3;
                    if tail > 0.0 && groups[0].1.iter().all(has_no_room) {
                        let room = room.with_available(available - tail);
                        let shorter = self.service.fragment(node, from, scope, room);
                        // (if the container still ends on the page, it has given up the margin at its bottom)
                        if shorter.iter().any(|fragment| fragment.end.is_none()) {
                            groups.clear();
                        }
                        groups.push((room, shorter));
                    }
                    // The notes of the calls in a fragment take room from it, so the fragment that
                    // fills the room can have more calls than the page can hold the notes of. The
                    // page is offered the fragments for the greatest height that leaves room for
                    // the notes of its fragment, too (and the ones that end earlier than the one
                    // that fills it, as for any height). The height is searched by bisection: the
                    // more room, the more content and the more calls. It is known if all the notes are
                    // of calls in front of the container.
                    let (notes_ahead, area) = (labels[0].notes, labels[0].footnote_area);
                    // (the last page has all of the container, wherever the notes go)
                    let calls_notes = !take_rest && self.service.container_calls_footnotes(node, from, scope);
                    let ahead = self.notes_extent(notes_ahead, &[], area, lists);
                    if calls_notes || ahead > 0.0 {
                        let fits = |kernel: &mut Self, found: &[crate::Fragment], lists: &mut WalkLists| -> bool {
                            found.iter().any(|fragment| {
                                let calls = kernel.service.container_footnote_calls(node, from, fragment.end, scope);
                                let taken = kernel.notes_extent(notes_ahead, &calls, area, lists);
                                fragment.used + taken <= available + 1.0e-3
                            })
                        };
                        let first = groups[0].1.clone();
                        let has_room = fits(self, &first, lists);
                        if !has_room && !calls_notes && available > ahead {
                            let room = room.with_available(available - ahead);
                            groups.push((room, self.service.fragment(node, from, scope, room)));
                        }
                        if !has_room && calls_notes {
                            let (mut low, mut high) = (0.0f64, available);
                            let mut best: Option<(Room, Rc<[crate::Fragment]>)> = None;
                            while high - low > 2.0 {
                                let height = (low + high) / 2.0;
                                let room = room.with_available(height);
                                let found = self.service.fragment(node, from, scope, room);
                                if fits(self, &found, lists) {
                                    best = Some((room, found));
                                    low = height;
                                } else {
                                    high = height;
                                }
                            }
                            groups.extend(best);
                        }
                    }
                    // The floats of the page that the fragment calls for wait for the next page:
                    // they take room at its top, from the rest of the container.
                    let calls = self.container_floats(item, node);
                    let mut ended = None;
                    let mut seen_ends: Vec<Option<ContainerCut>> = vec![];
                    for &(room, ref found) in groups.iter() {
                    for fragment in found.iter() {
                        // (the same fragment for another room is not another way to end the page)
                        if seen_ends.contains(&fragment.end) {
                            continue;
                        }
                        seen_ends.push(fragment.end);
                        let page_fragment = PageFragment {
                            container: node,
                            from,
                            scope,
                            room,
                            end: fragment.end,
                        };
                        let Some(end) = fragment.end else {
                            ended = Some((*fragment, page_fragment));
                            continue;
                        };
                        // (the last page has the whole container)
                        if take_rest {
                            continue;
                        }
                        // the page ends inside the container
                        let token = self.tokens.intern(Position::InContainer { item, cut: end });
                        if problem.is_page_break(fragment.end_kind, fragment.end_level) && !self.page_breaks.contains(&token) {
                            self.page_breaks.push(token);
                        }
                        let kind = if avoid_inside && !fragment.end_kind.is_forced() {
                            BreakKind::Avoid
                        } else {
                            fragment.end_kind
                        };
                        let legal = Legal {
                            kind,
                            cut: None,
                            orphans: broken_orphans || fragment.orphan_violation || fragment.avoid_violation,
                            widows: broken_widows || fragment.widow_violation,
                            // (a container that is split ends with the lines of its own flow)
                            hyphen: crate::HyphenLimit::None,
                            hyphen_extent: 0.0,
                            blocks_cut: 0,
                            floats_left: fragment.floats_left,
                            footnotes: footnotes.plus(fragment.footnotes),
                        };
                        let found = Found { token, legal, widows: false, spec, kind: page_kind, index: start.index };
                        let mut waiting_label = labels[0];
                        for called in self.called_by(calls.clone(), from, Some(end)) {
                            lists.floats.push(&mut waiting_label.deferred, called);
                        }
                        // the notes of the calls in the fragment are on its page (if there is room
                        // for them: they are chosen with the fragment, which is why the page is
                        // offered the fragments that end earlier)
                        for call in self.service.container_footnote_calls(node, from, Some(end), scope) {
                            lists.notes.push(&mut waiting_label.notes, PendingNote::new(call.note));
                            if call.policy != crate::FootnotePolicy::Auto {
                                lists.required_notes.push(&mut waiting_label.required_notes, call.note);
                            }
                        }
                        if self.emit(
                            record,
                            &found,
                            &waiting_label,
                            pending + fragment.used,
                            None,
                            start_paragraph,
                            &mut first,
                            (on_page, record.then_some(page_fragment)),
                            fills,
                            lists,
                        ) != Emit::Go
                        {
                            return;
                        }
                    }
                    }
                    // The page cannot go on behind a container that continues on the next one.
                    let Some((fragment, page_fragment)) = ended else {
                        debug_assert!(!take_rest, "the last page does not have the whole container");
                        return;
                    };
                    labels[0].used += pending + fragment.used;
                    for called in self.called_by(calls, from, None) {
                        lists.floats.push(&mut labels[0].deferred, called);
                    }
                    for call in self.service.container_footnote_calls(node, from, None, scope) {
                        lists.notes.push(&mut labels[0].notes, PendingNote::new(call.note));
                        if call.policy != crate::FootnotePolicy::Auto {
                            lists.required_notes.push(&mut labels[0].required_notes, call.note);
                        }
                    }
                    broken_orphans |= fragment.orphan_violation || fragment.avoid_violation;
                    broken_widows |= fragment.widow_violation;
                    footnotes = footnotes.plus(fragment.footnotes);
                    if record {
                        on_page.push(page_fragment);
                    }
                    item += 1;
                }
            }
        }
        let end = self.tokens.intern(Position::Item(items.len()));
        if start.at != end {
            let legal = Legal { orphans: broken_orphans, widows: broken_widows, footnotes, ..Legal::new(BreakKind::Allowed, None) };
            let found = Found { token: end, legal, widows: false, spec, kind: page_kind, index: start.index };
            for label in labels.iter_mut() {
                label.end_margin = label.pending;
                self.emit(record, &found, label, 0.0, None, start_paragraph, &mut first, (on_page, None), fills, lists);
            }
        }
    }

    /// Whether the `item` or anything in front of it calls for a footnote, which can be on the page of the item then. (The
    /// width `inline` of the page has no effect on it.)
    fn calls_up_to(&mut self, item: usize, inline: f32) -> bool {
        let first = match self.first_call {
            Some(first) => first,
            None => {
                let first = (0..self.problem.items.len()).find(|&item| match self.problem.items[item] {
                    Item::Box { .. } => !self.service.box_footnote_calls(item).is_empty(),
                    Item::Paragraph { id, .. } => !self.service.footnote_calls(id, None, None).is_empty(),
                    Item::Container { node, .. } => self.service.container_calls_footnotes(node, None, Scope { root: None, inline }),
                    _ => false,
                });
                *self.first_call.insert(first.unwrap_or(usize::MAX))
            }
        };
        first <= item
    }

    /// Whether a container is never split, for all ways to fill the page up to it. The extents that it has for them
    /// are in `lists.extents` then.
    fn kept_whole(&mut self, container: BoxRef, labels: &[Label], lists: &mut WalkLists) -> bool {
        lists.extents.clear();
        labels.iter().all(|label| {
            let extent = self.service.kept_whole(container, label.scope);
            lists.extents.extend(extent);
            extent.is_some()
        })
    }

    /// How high the boxes behind an `item` are that no break separates from it, on a page that is filled up to it as `label`
    /// says.
    fn tail(&mut self, item: usize, label: &Label, lists: &WalkLists) -> f64 {
        let problem = self.problem;
        let (mut scope, mut frames) = (label.scope, label.frames);
        let (mut used, mut pending) = (0.0, 0.0);
        for item in &problem.items[item + 1..] {
            match *item {
                Item::Gap { node } => pending += self.extent_in(scope, node),
                Item::Box { node } => {
                    let own = self.extent_in(scope, node);
                    if own != 0.0 || pending <= 0.0 {
                        used += std::mem::take(&mut pending) + own;
                    }
                }
                // (the box around the item ends, which can be laid out for itself: beside a float)
                Item::Leave => scope = lists.frames.pop(&mut frames).map_or(scope, |frame| frame.scope),
                Item::Contain | Item::Floats { .. } => {}
                _ => break,
            }
        }
        used
    }

    fn extent_in(&mut self, scope: Scope, node: crate::NodeRef) -> f64 {
        match scope.root {
            None => self.service.extent(node, scope.inline),
            Some(root) => self.service.extent_in(root, node, scope.inline),
        }
    }

    fn lines_of(&mut self, scope: Scope, par: crate::ParId, from: Option<Cut>, room: &[PlacedFloat]) -> Rc<[crate::ParLine]> {
        match scope.root {
            None => self.service.lines(par, from, scope.inline, room),
            Some(root) => self.service.lines_in(root, par, from, scope.inline, room),
        }
    }

    /// The walk comes to the start of a float beside the text, or to a box that clears floats or
    /// avoids them (`item`): the service places it on the page.
    fn enter(&mut self, item: usize, record: bool, label: &mut Label, lists: &mut WalkLists) {
        let room = &mut lists.beside_buffer;
        room.clear();
        lists.beside.extend_into(label.beside, room);
        let frame = Frame {
            float: None,
            used: label.used,
            pending: label.pending,
            leading: label.leading,
            scope: label.scope,
            floats: label.beside,
        };
        match self.problem.items[item] {
            Item::FloatStart { node, gap } => {
                // (a float at the top of the page keeps its margin, but the margin of the text in front
                // of it is discarded)
                let gap = if label.leading { 0.0 } else { self.extent_in(label.scope, gap) };
                let float = self.service.place_float(label.scope, node, room, label.used + label.pending + gap);
                lists.frames.push(&mut label.frames, Frame { float: Some(float), ..frame });
                // (the text in front of the float is on the page, wherever the page ends in the float)
                label.reach = label.reach.max(label.used);
                label.used = float.top;
                label.pending = 0.0;
                label.beside = Chain::default();
            }
            Item::Enter { node } | Item::Clear { node } => {
                let top = label.used + label.pending;
                let placed = self.service.place_box(label.scope, node, room, top);
                let enters = matches!(self.problem.items[item], Item::Enter { .. });
                if record && (placed.no_room || (enters && !room.is_empty())) {
                    // (what is pending can have margins that are inside of the box in front)
                    let moved = placed.top - top;
                    let gap = match item.checked_sub(1).map(|before| self.problem.items[before]) {
                        Some(Item::Gap { node }) if !label.leading => self.extent_in(label.scope, node),
                        _ => 0.0,
                    };
                    let gap = (enters && moved > 0.0).then_some(gap + moved);
                    lists.decisions.push(&mut label.decisions, Beside { item, scope: label.scope, float: None, inline: placed.inline, gap, no_room: placed.no_room });
                }
                if placed.top != top {
                    label.used = placed.top;
                    label.pending = 0.0;
                    label.leading = false;
                }
                if enters {
                    lists.frames.push(&mut label.frames, frame);
                    label.beside = Chain::default();
                    if let Some(inline) = placed.inline {
                        label.scope = Scope { root: Some(node), inline };
                    }
                }
            }
            _ => {}
        }
    }

    /// The room that the notes that wait and the notes of `calls` take in the footnote area, if
    /// they are all placed on the page.
    fn notes_extent(
        &mut self,
        ahead: Chain<PendingNote>,
        calls: &[crate::FootnoteCall],
        area: crate::FootnoteArea,
        lists: &mut WalkLists,
    ) -> f64 {
        let WalkLists { notes, note_buffer, .. } = lists;
        note_buffer.clear();
        notes.extend_into(ahead, note_buffer);
        note_buffer.extend(calls.iter().map(|call| PendingNote::new(call.note)));
        let mut total = 0.0;
        for index in 0..note_buffer.len() {
            let note = note_buffer[index];
            if let Some(part) = self.service.footnote_part(note.note, note.start, area.inline_size, f64::MAX / 4.0, true) {
                total += part.used;
            }
        }
        if total <= 0.0 {
            return 0.0;
        }
        let capped = area.max_content_height.map_or(total, |cap| total.min(f64::from(cap)));
        capped + f64::from(area.overhead)
    }

    /// Can the paragraph's block calls start when all notes ahead of them are taken
    /// into account? If they cannot start even on a fresh page, fall back to line.
    fn block_calls_fit(
        &mut self,
        calls: &[crate::FootnoteCall],
        ahead: Chain<PendingNote>,
        area: crate::FootnoteArea,
        room: f64,
        lists: &mut WalkLists,
    ) -> bool {
        if room < 0.0 {
            return false;
        }
        let WalkLists { notes, note_buffer, placed_buffer, carry_buffer, .. } = lists;
        note_buffer.clear();
        notes.extend_into(ahead, note_buffer);
        note_buffer.extend(calls.iter().map(|call| PendingNote::new(call.note)));
        placed_buffer.clear();
        carry_buffer.clear();
        self.fill_notes(note_buffer, area, room, Notes::BesideText, true, placed_buffer, carry_buffer);
        calls.iter().filter(|call| call.policy == crate::FootnotePolicy::Block)
            .all(|call| !self.note_waits_to_start(carry_buffer, call.note))
    }

    /// Whether `note` is among the notes that wait (`carry`, keys) and has not started.
    fn note_waits_to_start(&self, carry: &[usize], note: BoxRef) -> bool {
        carry.iter().filter_map(|&key| self.pending_note(key))
            .any(|pending| pending.note == note && !pending.is_continuation())
    }

    fn insertion(&self, key: usize) -> Option<&Insertion> {
        self.insertions.get(key.checked_sub(self.problem.items.len())?)
    }

    fn pending_note(&self, key: usize) -> Option<PendingNote> {
        match self.insertion(key) {
            Some(Insertion::PendingNote(note)) => Some(*note),
            _ => None,
        }
    }

    fn note_key(&mut self, note: PendingNote) -> usize {
        *self.pending_notes.entry(note).or_insert_with(|| {
            let key = self.problem.items.len() + self.insertions.len();
            self.insertions.push(Insertion::PendingNote(note));
            key
        })
    }

    /// Notes form a queue. Only the head can be split, and a note cannot overtake a
    /// preceding note that has any content left. (All of them are placed whole if no page follows.)
    /// The keys of the notes that are placed are appended to `placed`, and the keys of the ones that
    /// wait to `carry`.
    #[allow(clippy::too_many_arguments)]
    fn fill_notes(
        &mut self,
        notes: &[PendingNote],
        area: crate::FootnoteArea,
        room: f64,
        how: Notes,
        allow_split: bool,
        placed: &mut Vec<usize>,
        carry: &mut Vec<usize>,
    ) -> NoteFill {
        let overhead = f64::from(area.overhead);
        let room = room - overhead;
        let capacity = match how {
            Notes::BesideText => area.max_content_height.map_or(room, |cap| room.min(f64::from(cap))),
            Notes::Alone => room,
            Notes::All => f64::MAX / 4.0,
        };
        let mut fill = NoteFill::default();
        for (index, &note) in notes.iter().enumerate() {
            let force = how == Notes::All || (how == Notes::Alone && index == 0);
            let part = self.service.footnote_part(note.note, note.start, area.inline_size, capacity - fill.used, force);
            let Some(part) = part.filter(|part| allow_split || part.end.is_none()) else {
                carry.extend(notes[index..].iter().map(|&note| self.note_key(note)));
                fill.start_delay = notes[index..].iter().filter(|note| !note.is_continuation()).count() as u32;
                break;
            };
            let key = *self.placed_notes.entry((note, part.end, part.used.to_bits())).or_insert_with(|| {
                let key = self.problem.items.len() + self.insertions.len();
                let fragment = crate::FootnoteFragment { note: note.note, start: note.start, part };
                self.insertions.push(Insertion::Footnote(fragment));
                key
            });
            placed.push(key);
            fill.placed += 1;
            fill.used += part.used;
            if let Some(start) = part.end {
                debug_assert!(start.order() > note.start.order());
                carry.push(self.note_key(PendingNote { start, ..note }));
                carry.extend(notes[index + 1..].iter().map(|&note| self.note_key(note)));
                fill.splits = 1;
                fill.start_delay = (notes.len() - index - 1) as u32;
                break;
            }
        }
        if fill.placed > 0 {
            let limit = area.max_content_height.map_or(f64::INFINITY, f64::from);
            fill.above_limit = how == Notes::All && fill.used > limit + 1.0e-3;
            fill.used += overhead;
        }
        fill
    }

    /// The box and the place of a float of a list: an item of the flow, or a float that is called
    /// for inside of a container.
    fn float_box(&self, key: usize) -> Option<(BoxRef, FloatSide)> {
        let items = &self.problem.items;
        if key < items.len() {
            match items[key] {
                Item::Float { node, side } => Some((node, side)),
                _ => None,
            }
        } else {
            match self.insertion(key)? {
                Insertion::ContainerFloat(float) => Some((float.node, float.side)),
                Insertion::Footnote(fragment) => Some((fragment.note, FloatSide::Footnote)),
                Insertion::PendingNote(_) => None,
            }
        }
    }

    /// The extent of the float of a list on a page.
    fn float_extent_of(&mut self, key: usize, page_inline: f32) -> f64 {
        let (node, _) = self.float_box(key).unwrap_or_else(|| panic!("{key} is no float"));
        self.service.float_extent(node, page_inline)
    }

    /// The floats of a container that belong to the page, as numbers (entries of a list of floats).
    fn container_floats(&mut self, item: usize, container: BoxRef) -> std::ops::Range<usize> {
        if let Some(range) = self.hoisted_of.get(&item) {
            return range.clone();
        }
        let floats = self.service.container_floats(container);
        let first = self.insertions.len();
        self.insertions.extend(floats.iter().copied().map(Insertion::ContainerFloat));
        let range = first..self.insertions.len();
        self.hoisted_of.insert(item, range.clone());
        range
    }

    /// The floats that a fragment of the container `item` calls for: the ones that are called for
    /// in front of the end of the fragment and not in front of its start.
    /// `calls` are the floats of the container ([`container_floats`](Self::container_floats)).
    fn called_by(
        &self,
        calls: std::ops::Range<usize>,
        from: Option<ContainerCut>,
        end: Option<ContainerCut>,
    ) -> impl Iterator<Item = usize> + '_ {
        let len = self.problem.items.len();
        calls
            .filter(move|&number| {
                let Insertion::ContainerFloat(float) = self.insertions[number] else {
                    unreachable!("only container floats are in this range");
                };
                let anchor = float.anchor;
                // (in front of an item that a paragraph that is cut has started in: called for
                // by the fragment that started it)
                let after_start = match from {
                    None => true,
                    Some(ContainerCut { item, cut: None, .. }) => anchor >= item,
                    Some(ContainerCut { item, cut: Some(_), .. }) => anchor > item,
                };
                let before_end = match end {
                    None => true,
                    Some(ContainerCut { item, cut: None, .. }) => anchor < item,
                    Some(ContainerCut { item, cut: Some(_), .. }) => anchor <= item,
                };
                after_start && before_end
            })
            .map(move |number| len + number)
    }

    /// Places the floats that wait at the start of a page, in order, while they take at most
    /// `fraction` of the page. The first float that does not fit and all that follow it wait on.
    fn place_carried(&mut self, carried: &[usize], spec: PageSpec, fraction: f64, label: &mut Label, floats: &mut Chains<usize>) {
        let cap = f64::from(spec.block_size) * fraction;
        for &item in carried {
            let extent = self.float_extent_of(item, spec.inline_size);
            if label.deferred.is_empty() && label.float_space + extent <= cap {
                label.float_space += extent;
                floats.push(&mut label.placed, item);
            } else {
                floats.push(&mut label.deferred, item);
            }
        }
    }

    /// Lists the page of floats that can start at the place `at` with the floats that wait: it
    /// takes as many as fit on a page (and at least the first, which overflows if it is taller
    /// than the page), and it ends where it starts.
    fn float_page(
        &mut self,
        carried: &[usize],
        spec: PageSpec,
        kind: PageKind,
        at: BreakToken,
        all: bool,
    ) -> PageFill {
        let room = f64::from(spec.block_size);
        // (the floats keep their order: the ones that are placed are the first of them)
        let (mut space, mut placed) = (0.0, 0);
        for (index, &item) in carried.iter().enumerate() {
            let extent = self.float_extent_of(item, spec.inline_size);
            if placed == index && (all || placed == 0 || space + extent <= room) {
                space += extent;
                placed += 1;
            }
        }
        let used = space as f32;
        let (placed, carry) = carried.split_at(placed);
        let placed = self.float_list(placed);
        let carry = self.float_list(carry);
        PageFill {
            end: at,
            spec,
            kind,
            index: 0,
            used,
            room_beside: 0.0,
            end_kind: BreakKind::Allowed,
            orphan_violation: false,
            widow_violation: false,
            overflow: used > spec.block_size,
            passed_breaks: 0,
            floats_left: false,
            hyphen_end: crate::HyphenLimit::None,
            hyphen_extent: 0.0,
            line_demerits: 0.0,
            line_extent: 0.0,
            choices: ChoiceId::NONE,
            floats_used: used,
            footnote_policy_violations: 0,
            footnote_start_delay: 0,
            footnote_penalty: 0,
            end_margin: 0.0,
            repeated: 0.0,
            placed,
            carry,
        }
    }

    /// The empty room between the end of the text and the bottom of the floats beside it, as the height that
    /// it has at the full width of the page.
    fn room_beside(label: &Label, text: f64, reach: f64, lists: &WalkLists) -> f64 {
        // (where the page ends inside a float, what follows the float is on the next page)
        if reach <= text || lists.frames.rev(label.frames).any(|frame| frame.float.is_some()) {
            return 0.0;
        }
        // the floats beside the page's own text, also where the page ends in a box beside them
        let (floats, scope) = lists.frames.first(label.frames).map_or((label.beside, label.scope), |frame| (frame.floats, frame.scope));
        let width = f64::from(scope.inline);
        let taken = |float: PlacedFloat| {
            let height = (float.bottom.min(reach) - float.top.max(text)).max(0.0);
            // (a float can be wider than the page)
            height * (f64::from(float.right.min(scope.inline)) - f64::from(float.left.max(0.0))).max(0.0)
        };
        let taken: f64 = if width > 0.0 { lists.beside.rev(floats).map(taken).sum::<f64>() / width } else { 0.0 };
        (reach - text - taken).max(0.0)
    }

    /// Adds the fill of the page that ends at the token, with the way to break its paragraphs that
    /// the label is, and `add` more room used. `on_this_page` is the number of lines of the
    /// paragraph that the page starts in that it has, if it ends in it.
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        record: bool,
        found: &Found,
        label: &Label,
        add: f64,
        on_this_page: Option<u32>,
        start_paragraph: Option<StartParagraph>,
        first: &mut bool,
        (fragments, last_fragment): (&[PageFragment], Option<PageFragment>),
        fills: &mut Fills,
        lists: &mut WalkLists,
    ) -> Emit {
        let Found { token: end, legal, widows, spec, kind, index } = *found;
        // the footer rows of a table that the page ends inside of are repeated behind its last row
        let footer = self.footer_room(self.tokens.position(end).item(), spec);
        let text = label.reach.max(label.used + add);
        let end_margin = (label.used + add + label.end_margin).max(label.margin_reach) - text;
        let end_margin = end_margin.max(0.0);
        let room_beside = Self::room_beside(label, label.used + add, label.reach.min(f64::from(spec.block_size)), lists);
        let body = text + label.float_space + footer;
        let overflow = body as f32 > spec.block_size;
        // The margin of a float does not adjoin a break, so its margin box has to be on the page.
        let reach = label.reach.max(label.margin_reach);
        let float_overflow = (reach + label.float_space + footer) as f32 > spec.block_size;
        // A page that is too full does not take the break after it, unless there is no break
        // in between: its content then gets a page of its own.
        // (A float beside the text that is taller than the page is below its bottom anyway: what is
        // beside it goes on as long as it fits.)
        if (overflow || float_overflow) && !*first {
            let text = label.shown.unwrap_or(label.used + add) + label.float_space + footer;
            // (nothing is lost of what is behind `shown`)
            let goes_on = text as f32 <= spec.block_size || (label.shown.is_some() && text <= self.accepted_text);
            if reach > self.accepted_reach || !goes_on {
                if let Some(walk) = self.without_notes {
                    if body - footer - self.dip(spec.inline_size) < walk.first {
                        self.incomplete();
                    }
                }
                return Emit::Dropped;
            }
        }
        if *first {
            self.accepted_reach = reach;
            self.accepted_text = label.used + add + label.float_space + footer;
            if let Some(walk) = &mut self.without_notes {
                walk.first = body;
            }
        }
        // A left or right break can insert a blank physical page. A continuation
        // must finish before this boundary, and a new note may wait intact.
        let sided_break = matches!(legal.kind, BreakKind::ForcedLeft | BreakKind::ForcedRight);
        // the floats of the page and the ones that wait, and then the notes of each
        let WalkLists { choices, notes: note_lists, required_notes, floats, note_buffer, choice_buffer, placed_buffer, carry_buffer, decisions, decision_buffer, .. } = lists;
        placed_buffer.clear();
        floats.extend_into(label.placed, placed_buffer);
        carry_buffer.clear();
        floats.extend_into(label.deferred, carry_buffer);
        let deferred = carry_buffer.len();
        let notes = if label.notes.is_empty() {
            NoteFill::default()
        } else {
            note_buffer.clear();
            note_lists.extend_into(label.notes, note_buffer);
            let room = f64::from(spec.block_size) - body;
            let how = if self.takes_rest(index) { Notes::All } else { Notes::BesideText };
            self.fill_notes(note_buffer, label.footnote_area, room, how, !sided_break, placed_buffer, carry_buffer)
        };
        // (only where all of the notes have to be on the page can they be more than it has room for)
        let overflow = overflow || (self.takes_rest(index) && (body + notes.used) as f32 > spec.block_size);
        if notes.placed == 0 && note_lists.first(label.notes).is_some_and(|note| note.is_continuation()) {
            return if legal.kind.is_forced() { Emit::Stop } else { Emit::Go };
        }
        let waiting_notes = &carry_buffer[deferred..];
        let footnote_policy_violations = legal.blocks_cut + u32::from(notes.above_limit) + required_notes.rev(label.required_notes)
            .filter(|&note| self.note_waits_to_start(waiting_notes, note)).count() as u32;
        let blank = sided_break && {
            let next_kind = match kind {
                PageKind::First => self.kind(1),
                PageKind::Left => PageKind::Right,
                PageKind::Right => PageKind::Left,
            };
            matches!((legal.kind, next_kind),
                (BreakKind::ForcedLeft, PageKind::Right) | (BreakKind::ForcedRight, PageKind::Left))
        };
        *first = false;
        let orphan_violation = legal.orphans
            || legal
                .cut
                .is_some_and(|(on_page, orphans)| on_page < orphans);
        let widows = widows || widow_violation(start_paragraph, label.tail, on_this_page);
        choice_buffer.clear();
        choices.extend_into(label.choices, choice_buffer);
        let choices = self.choice_id(choice_buffer);
        decision_buffer.clear();
        decisions.extend_into(label.decisions, decision_buffer);
        let placed = self.float_list(placed_buffer);
        let carry = self.float_list(carry_buffer);
        fills.push(PageFill {
            end,
            spec,
            kind,
            index,
            used: (body + notes.used) as f32,
            room_beside: room_beside as f32,
            end_kind: legal.kind,
            orphan_violation,
            widow_violation: widows || legal.widows,
            overflow,
            passed_breaks: self.passed_breaks,
            floats_left: legal.floats_left,
            hyphen_end: legal.hyphen,
            hyphen_extent: legal.hyphen_extent,
            line_demerits: label.excess(),
            line_extent: if label.lines > 0 { (label.line_extent / f64::from(label.lines)) as f32 } else { 0.0 },
            choices,
            floats_used: (label.float_space + notes.used) as f32,
            footnote_policy_violations: footnote_policy_violations + legal.footnotes.policy_violations,
            footnote_start_delay: notes.start_delay * (1 + u32::from(blank)) + legal.footnotes.start_delay,
            footnote_penalty: notes.splits + legal.footnotes.splits,
            end_margin: end_margin as f32,
            repeated: (label.repeated + footer) as f32,
            placed,
            carry,
        }, record, fragments, last_fragment, decision_buffer);
        if legal.kind.is_forced() {
            Emit::Stop
        } else {
            Emit::Go
        }
    }

    /// The room that the footer rows of the tables take on a page that ends in front of or inside of the `item`, if the
    /// next page goes on inside of them and the footer is not more than a quarter of the page
    /// (CSS Tables 3, 6.2).
    fn footer_room(&mut self, item: usize, spec: PageSpec) -> f64 {
        let problem = self.problem;
        let mut room = 0.0;
        for repeat in problem.repeats.iter().filter(|repeat| repeat.footer && repeat.from < item && item <= repeat.to) {
            let extent = self.service.extent(repeat.node, spec.inline_size);
            if extent * 4.0 <= f64::from(spec.block_size) {
                room += extent;
            }
        }
        room
    }

    /// The number of a list of choices.
    fn choice_id(&mut self, choices: &[Choice]) -> ChoiceId {
        ChoiceId(self.choices.number(choices))
    }

    /// The ways to break the paragraphs of a page that are not the first.
    pub fn choices(&self, id: ChoiceId) -> &[Choice] {
        self.choices.get(id.0)
    }

    /// Checks a solution and returns its pages.
    pub fn realize(&mut self, solution: &Solution) -> Result<Vec<PageFill>, Invalid> {
        let mut pages = vec![];
        self.realize_into(solution, &mut pages)?;
        Ok(pages)
    }

    /// Like [`realize`](Self::realize), with the pages written into `pages` (which is cleared
    /// first), so that a caller keeps one buffer for them.
    pub fn realize_into(&mut self, solution: &Solution, pages: &mut Vec<PageFill>) -> Result<(), Invalid> {
        pages.clear();
        let first = self.first_page();
        if solution.pages.first() != Some(&first) {
            return Err(Invalid::FirstPage);
        }
        if self.is_end(first.at) && first.carry == FloatList::NONE {
            // nothing to paginate
            return Ok(());
        }
        // the last entry of the solution of a fragment is where the last page ends
        let (starts, last_end) = match solution.fragment_end().filter(|_| self.problem.fragment) {
            Some((starts, end)) => (starts, Some(end)),
            None => (&solution.pages[..], None),
        };
        let end = self.tokens.intern(Position::Item(self.problem.items.len()));
        for (page, &start) in starts.iter().enumerate() {
            self.candidates(&start);
            let next = starts.get(page + 1).or(last_end.as_ref());
            let expected = next.map_or(end, |next| next.at);
            let wanted = solution.choices.get(page).copied();
            let carry = next.map_or(FloatList::NONE, |next| next.carry);
            let found = self.listed.pages.iter().copied().find(|fill| {
                fill.end == expected && fill.carry == carry && wanted.is_none_or(|choices| fill.choices == choices)
            });
            let fill = match found {
                Some(fill) => fill,
                // A page can end at any cut of a paragraph, not only where a line ends when the
                // paragraph is broken for the page.
                None => match self.tokens.position(expected) {
                    Position::InParagraph { item, cut } => self
                        .fill_at(&start, item, cut)
                        .filter(|fill| fill.end == expected)
                        .ok_or(Invalid::NotACandidate { page })?,
                    _ => return Err(Invalid::NotACandidate { page }),
                },
            };
            let valid = match next {
                // (the end of a fragment is not the end of the document)
                Some(next) if page + 1 == starts.len() => {
                    self.is_end(fill.end) || self.next_page(&start, &fill).is_some_and(|after| after.at == next.at)
                }
                _ => self.next_page(&start, &fill) == next.copied(),
            };
            if !valid {
                return Err(Invalid::NotACandidate { page });
            }
            pages.push(fill);
        }
        Ok(())
    }
}

/// How high the content of a flow is at least, for [`Kernel::least_pages`].
struct Content {
    /// The most that a page has of it.
    room: f64,
    /// The number of pages there can be, and the number that the content takes at least.
    most: usize,
    pages: usize,
    /// The height up to here, and from the last place where every page can end.
    height: f64,
    unbroken: f64,
}

impl Content {
    fn new(block_size: f32, most: usize) -> Content {
        // (the walk rounds what a page has to an `f32`, and adds it up in another order)
        let room = f64::from(block_size) * (1.0 + 1.0e-6) + 1.0e-3;
        Content { room, most, pages: 1, height: 0.0, unbroken: 0.0 }
    }

    fn add(&mut self, extent: f64) {
        self.height += extent;
        self.unbroken += extent;
    }

    /// Whether a page can end here, or behind here in content that does not count, without having more
    /// than its height because there was no break before.
    fn fits(&self) -> bool {
        self.unbroken <= self.room
    }

    /// Every page can end here. Whether what follows can say more about the number of pages.
    fn can_end(&mut self) -> bool {
        if !self.fits() {
            return false;
        }
        self.unbroken = 0.0;
        self.pages = self.pages.max((self.height / self.room).ceil() as usize).min(self.most);
        self.pages < self.most
    }
}

/// Whether the page has fewer lines of the paragraph that it starts in than `widows`, where the
/// page ends after `on_page` lines of that paragraph, or not in it.
fn widow_violation(start: Option<StartParagraph>, tail: Option<u32>, on_page: Option<u32>) -> bool {
    start.is_some_and(|start| on_page.or(tail).is_some_and(|lines| lines < start.widows))
}
