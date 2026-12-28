use crate::beside::{PlacedBox, PlacedFloat, Scope};
use crate::columns::{plan_columns, ColumnFill, ColumnRoom, Columns, Content, Numbering};
use crate::flow::{BoxRef, BreakKind, BreakLevel, Item, NodeRef, PageTable, ParId, Problem, Repeat};
use crate::lanes::{fill_row, CutLists, LaneCut, Places, RowFill};
use crate::store::Numbered;
use crate::token::{ContainerCut, Cut, NoteList};
use std::num::NonZeroU32;
use std::rc::Rc;

/// A float of the page that is called for inside of a container with columns.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ContainerFloat {
    /// The box of the float, which the layout service knows the extent of on a page
    /// ([`LayoutService::float_extent`]).
    pub node: BoxRef,
    pub side: crate::FloatSide,
    /// The float is called for in front of this item of the content of the container (by the number
    /// that the item has in a [`ContainerCut`]): it is called for by the fragment of the container
    /// that has the item (or the part of it in front of the cut, if the item is cut).
    pub anchor: u32,
}

/// Where a line that ends in a hyphen should not be the last line of a page or a column, as
/// `hyphenate-limit-last` says of the element that the line is in. The kernel counts a page
/// that ends after such a line (see [`PageFill::hyphen_end`](crate::PageFill::hyphen_end)).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum HyphenLimit {
    /// No restriction.
    #[default]
    None,
    /// Not before a spread break: the last line of the page on the right of a spread.
    Spread,
    /// Not before a page break (or a spread break).
    Page,
    /// Not before a column break (or a page or spread break).
    Column,
}

/// A line of a paragraph of the flow.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct ParLine {
    /// Whether the line ends in a hyphen, and where it should not be the last line (a line that
    /// does not end in a hyphen has [`HyphenLimit::None`]).
    pub hyphen_limit: HyphenLimit,
    /// The height of the line.
    pub extent: f64,
    /// The cut behind the line, where a page that ends after the line is continued. Services that
    /// report footnotes supply a cut for every line, including the last. In
    /// [`LayoutService::lines_to`], the last line ends at the cut that was asked for.
    pub end: Cut,
    /// The demerits of the line when the paragraph is broken as the breaker counts them (the
    /// optimum has the least of them), or 0 for a service that does not count them. A page that
    /// has some of the lines of a breaking has their demerits.
    pub demerits: f64,
    /// The badness of the line (TeX's, 0 for a line whose spaces are as they are, and 100 for
    /// a line that stretches or shrinks them as far as their stretch or shrink), or 0 for a
    /// service that does not count it. A breaking with a line that is worse than the tolerance is
    /// not a way that a document that asks for tolerable lines takes.
    pub badness: f64,
}

/// The room that a page or a column has for a fragment of a container.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Room {
    /// The height that is left on the page or in the column.
    pub available: f64,
    /// The height that there is where the container can go on if nothing else is there. What is higher than that
    /// has no room on the next page, either, so a lane of a row does not wait for that page with it
    /// ([`fill_row`](crate::fill_row)).
    pub fresh: f64,
    /// The page or the column is the last one there can be: the fragment has all that is left of
    /// the container.
    pub last: bool,
    /// Whether a forced break of the page level in the container ends the fragment. (It does not if
    /// the columns that the container is in are not split over pages.)
    pub page_breaks: bool,
}

impl Room {
    /// The room on a page of the document.
    pub fn page(available: f64) -> Self {
        Room { available, fresh: available, last: false, page_breaks: true }
    }

    /// The same page or column with another height left.
    pub fn with_available(self, available: f64) -> Self {
        Room { available, ..self }
    }
}

/// A way for a fragment of a container to end: what a page has of the container.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Fragment {
    /// Where the next fragment starts, or `None` if the container ends in this one.
    pub end: Option<ContainerCut>,
    /// The extent of the fragment on the page: its columns, and the padding and the border at
    /// the top (of the first fragment) and at the bottom (of the last).
    pub used: f64,
    /// The kind of the break at the end of the fragment: forced at a forced break of the page
    /// level (or of the column level behind the last column), else allowed or to be avoided.
    pub end_kind: BreakKind,
    /// The level of that break: a forced break of the page level ends everything that the container is
    /// in, up to the page.
    pub end_level: BreakLevel,
    /// The rest of the container is only floats that found no room. A page that ends with such a fragment
    /// costs as much as one that is too full ([`CssCost::overflows`](crate::CssCost)).
    pub floats_left: bool,
    /// Some column of the fragment ends where it should not, or has fewer lines of a paragraph
    /// than `orphans` or `widows` ask for.
    pub orphan_violation: bool,
    pub widow_violation: bool,
    pub avoid_violation: bool,
    /// What it does to the footnotes that are in its columns.
    pub footnotes: FootnoteCost,
}

impl Fragment {
    /// Whether it ends where a break should be avoided, or breaks a rule inside, or a footnote in it is split or late.
    pub fn breaks_a_rule(&self) -> bool {
        self.end_kind == BreakKind::Avoid
            || self.orphan_violation
            || self.widow_violation
            || self.avoid_violation
            || self.footnotes != FootnoteCost::default()
    }
}

/// What is not as it should be about the footnotes of a page or of some columns.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub struct FootnoteCost {
    /// See [`PageFill::footnote_policy_violations`](crate::PageFill::footnote_policy_violations).
    pub policy_violations: u32,
    /// See [`PageFill::footnote_start_delay`](crate::PageFill::footnote_start_delay).
    pub start_delay: u32,
    /// See [`PageFill::footnote_penalty`](crate::PageFill::footnote_penalty).
    pub splits: u32,
}

impl FootnoteCost {
    pub fn plus(self, other: Self) -> Self {
        FootnoteCost {
            policy_violations: self.policy_violations + other.policy_violations,
            start_delay: self.start_delay + other.start_delay,
            splits: self.splits + other.splits,
        }
    }
}

/// How far the body backs up when a footnote cannot start on its call's page.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum FootnotePolicy {
    #[default]
    Auto,
    Line,
    Block,
}

/// A call in a paragraph and the placement policy of its note.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct FootnoteCall {
    pub note: BoxRef,
    pub policy: FootnotePolicy,
}

/// A piece of a note that can be placed at the given width.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct FootnotePart {
    /// Where the next fragment begins, or `None` if this finishes the note.
    pub end: Option<crate::Position>,
    pub used: f64,
}

/// A selected piece of a footnote and its position in that note's flow.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct FootnoteFragment {
    pub note: BoxRef,
    pub start: crate::Position,
    pub part: FootnotePart,
}

/// A footnote that waits for a page or a column, or goes on on it.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct PendingNote {
    pub note: BoxRef,
    /// Where it goes on in its own flow: at its start if nothing of it is on a page yet.
    pub start: crate::Position,
}

impl PendingNote {
    /// All of a note.
    pub fn new(note: BoxRef) -> Self {
        PendingNote { note, start: crate::Position::Item(0) }
    }

    pub(crate) fn is_continuation(&self) -> bool {
        self.start != crate::Position::Item(0)
    }
}

/// The lists of the footnotes that wait at the cuts of containers: equal lists have one number. Like the
/// [`CutLists`], the layout service keeps them for as long as it is asked about the document.
#[derive(Debug, Clone)]
pub struct NoteLists(Numbered<PendingNote>);

impl Default for NoteLists {
    fn default() -> Self {
        let mut lists = Numbered::default();
        // (the empty list gets the number 0)
        lists.clear();
        NoteLists(lists)
    }
}

impl NoteLists {
    pub fn get(&self, list: Option<NoteList>) -> &[PendingNote] {
        self.0.get(list.map_or(0, |list| list.0.get()))
    }

    /// The number of a list (`None` for the empty one).
    pub fn number(&mut self, notes: &[PendingNote]) -> Option<NoteList> {
        NonZeroU32::new(self.0.number(notes)).map(NoteList)
    }

    /// Takes the notes that `is_own` says are the ones of a container out of a cut of it: the notes, and the cut with the
    /// ones of the containers in it ([`LayoutService::take_notes`]).
    pub fn take(&mut self, cut: ContainerCut, is_own: impl Fn(BoxRef) -> bool) -> (Vec<PendingNote>, ContainerCut) {
        if cut.notes.is_none() {
            return (vec![], cut);
        }
        let (own, others): (Vec<_>, Vec<_>) = self.get(cut.notes).iter().partition(|pending| is_own(pending.note));
        (own, cut.with_notes(self.number(&others)))
    }

    /// Adds notes to the ones that wait at a cut ([`LayoutService::leave_notes`]).
    pub fn leave(&mut self, cut: ContainerCut, notes: &[PendingNote]) -> ContainerCut {
        if notes.is_empty() {
            return cut;
        }
        let all = [self.get(cut.notes), notes].concat();
        cut.with_notes(self.number(&all))
    }
}

/// Answers the questions of the kernel about sizes.
///
/// Extents are `f64` so that a service that has the positions of a galley can answer with their
/// differences, which add up exactly. There are no width classes: everything is asked for the
/// inline size of the page that it is on, and a service that caches does so by that size.
pub trait LayoutService {
    /// The extent of a `Box` or a `Gap` on a page.
    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f64;

    /// The lines of a paragraph of the flow on a page, from `from` (`None`: from the start of
    /// the paragraph) to its end. The paragraphs are rigid: the lines are what the paragraph
    /// has when it is broken for the page. The same arguments give the same lines, and the lines from
    /// where one of the lines of the whole paragraph ends are the ones that the whole paragraph has
    /// behind it.
    ///
    /// `room` are the floats beside the text that are beside the paragraph or below its top, relative
    /// to the top of the first of the lines: the lines beside them are narrower. A service that has
    /// no such floats ignores it.
    fn lines(&mut self, par: ParId, from: Option<Cut>, page_inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]>;

    /// The ways to break a paragraph of the flow on a page, from `from` (`None`: from the start of
    /// the paragraph) to its end: the breaking that [`lines`](Self::lines) gives, and then, if
    /// `extra` is not 0, breakings with `extra` lines fewer and more than it has at the least
    /// (the number of lines that the paragraph has when it is broken for the page, and the next
    /// ones; a number of lines that no breaking has is left out). Each has the least demerits that
    /// a breaking with its number of lines can have, and they are in the order of their number of
    /// lines, after the first. The same arguments give the same breakings.
    ///
    /// A service that has only one way to break a paragraph, as the default has, gives only that.
    fn variants(
        &mut self,
        par: ParId,
        from: Option<Cut>,
        page_inline: f32,
        room: &[PlacedFloat],
        extra: u32,
    ) -> Vec<Rc<[ParLine]>> {
        let _ = extra;
        vec![self.lines(par, from, page_inline, room)]
    }

    /// Whether [`variants`](Self::variants) can give more than one way to break the paragraph, from
    /// any place in it, if `extra` is not 0. A service that does not say so (the default) is taken to have
    /// them, which is never wrong, but the exact solver then has less to go by about how many
    /// pages the content needs.
    fn has_variants(&mut self, par: ParId) -> bool {
        let _ = par;
        true
    }

    /// The lines of the part of a paragraph from `from` to the cut `to`, which can be any place
    /// where the paragraph can be broken, not only a place where a line of [`lines`](Self::lines)
    /// ends. The last line ends at `to`, and it is a line like the others (it is not the last
    /// line of the paragraph), and the lines before it are broken to fit it. A service whose
    /// paragraphs can only be broken as [`lines`](Self::lines) has them returns the lines up to
    /// the line that ends at `to`, and panics if there is none.
    ///
    /// Only the place of `to` is used, and what comes with it (the state of the breaking, if the
    /// service has one) is not: the last of the lines that are returned has the cut as the
    /// service makes it. This is how a page break at any place of a paragraph is a break that can
    /// be made: see [`Kernel::fill_at`](crate::Kernel::fill_at).
    fn lines_to(&mut self, par: ParId, from: Option<Cut>, to: Cut, page_inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let lines = self.lines(par, from, page_inline, room);
        match lines.iter().position(|line| line.end == to) {
            Some(index) => Rc::from(&lines[..=index]),
            None => panic!("this layout service cannot break a paragraph at {to:?}"),
        }
    }

    /// Where a float beside the text (`float: left` or `right`) is on a page, if the text has come to
    /// the height `at`: its margin box, whose top is there or below, according to CSS 2, 9.5.1.
    /// `placed` are the floats in front of it in the same formatting context on the page, in order,
    /// and `scope` is what the text is laid out in. The height of the float is not known yet, and
    /// `bottom` is the top.
    ///
    /// A service that has no such floats is not asked.
    fn place_float(&mut self, scope: Scope, float: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedFloat {
        let _ = (scope, float, placed, at);
        panic!("the layout service has no floats beside the text")
    }

    /// Where the border box of a box of the text is on a page that has the floats `placed`, if it is
    /// at the height `at` without them. It is below the floats that it clears (CSS 2, 9.5.2), and
    /// below the ones that leave no room for it (9.5). Without floats it is at `at`, as wide as it is.
    fn place_box(&mut self, scope: Scope, node: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedBox {
        let _ = (scope, node, placed);
        PlacedBox { top: at, inline: None, no_room: false }
    }

    /// The floats in a box that is not split and does not contain them. Their block direction is measured
    /// from the bottom of the box.
    fn floats_in(&mut self, scope: Scope, node: BoxRef) -> Vec<PlacedFloat> {
        let _ = (scope, node);
        vec![]
    }

    /// The extent that a float takes on a page that is `page_inline` wide: its margin box, laid
    /// out on its own at the width of the page. Margins are not collapsed with anything.
    ///
    /// A service that has no floats is not asked.
    fn float_extent(&mut self, float: BoxRef, page_inline: f32) -> f64 {
        let _ = (float, page_inline);
        panic!("the layout service has no floats")
    }

    /// The footnotes called by the part of a paragraph between two cuts. A missing cut
    /// starts or ends at the paragraph boundary. Calls are returned in flow order.
    ///
    /// A note is in the footnote area of the page or in the one of a column. A service is asked about the calls
    /// for the pages of one problem, and only reports the ones whose notes are for these pages (this is
    /// so for all questions about calls).
    fn footnote_calls(&self, _par: ParId, _from: Option<Cut>, _to: Option<Cut>) -> Vec<FootnoteCall> {
        vec![]
    }

    /// The footnotes called by the part of the content of a container that a fragment of it has,
    /// from where the fragment starts to where it ends (`None`: the start or the end of the
    /// content). The notes belong to the page that the fragment is on. In flow order.
    fn container_footnote_calls(
        &mut self,
        _container: BoxRef,
        _from: Option<ContainerCut>,
        _to: Option<ContainerCut>,
        _scope: Scope,
    ) -> Vec<FootnoteCall> {
        vec![]
    }

    /// The extent of a container that is never split where it is laid out in `scope`, or `None` for one that can
    /// be: a page has all of it or nothing, as of an `Item::Box`, and the kernel does not ask for fragments of it. (A
    /// table row that is small compared to the page is one, but the flow of the document does not know its size.)
    fn kept_whole(&mut self, container: BoxRef, scope: Scope) -> Option<f64> {
        let _ = (container, scope);
        None
    }

    /// Whether a container calls for footnotes behind the place `from`: whether
    /// [`container_footnote_calls`](Self::container_footnote_calls) has any up to its end.
    fn container_calls_footnotes(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope) -> bool {
        !self.container_footnote_calls(container, from, None, scope).is_empty()
    }

    /// The footnotes called in the box of an item of the flow that is one piece (`Item::Box`),
    /// such as a row of a table: its notes are on the page that has the item.
    fn box_footnote_calls(&self, _item: usize) -> Vec<FootnoteCall> {
        vec![]
    }

    /// The best fragment of a note that fits. `force` is used on a page of notes when
    /// the first pending note must make progress, even if an indivisible box overflows.
    fn footnote_part(
        &mut self,
        note: BoxRef,
        start: crate::Position,
        inline: f32,
        available: f64,
        force: bool,
    ) -> Option<FootnotePart> {
        debug_assert_eq!(start, crate::Position::Item(0));
        let used = self.float_extent(note, inline);
        (used <= available || force).then_some(FootnotePart { end: None, used })
    }

    /// Takes the footnotes out of a cut of the container whose columns are chosen
    /// ([`plan_columns`](crate::plan_columns)) that wait for these columns, in order: the notes, and the cut with
    /// the ones that wait for the columns of the containers in it. The service knows which container a note
    /// is for: it has reported the call of it to the kernel of those columns
    /// ([`footnote_calls`](Self::footnote_calls)), and to no other. It keeps the lists ([`NoteLists`]).
    ///
    /// A service that has no footnotes in columns is not asked for more than this.
    fn take_notes(&mut self, cut: ContainerCut) -> (Vec<PendingNote>, ContainerCut) {
        (vec![], cut)
    }

    /// The cut with these footnotes, which wait for the columns of the next fragment.
    fn leave_notes(&mut self, cut: ContainerCut, notes: &[PendingNote]) -> ContainerCut {
        assert!(notes.is_empty(), "the layout service has no footnotes in columns");
        cut
    }

    /// The floats that are called for inside of a container with columns and belong to the page
    /// (`float-reference: page`): they are as wide as the page, and they take room from the
    /// fragment of the container on the page that they are placed on. In the order of the content.
    fn container_floats(&mut self, container: BoxRef) -> Rc<[ContainerFloat]> {
        let _ = container;
        Rc::from(vec![])
    }

    /// The storage for a kernel ([`Kernel::new`](crate::Kernel::new)): the service keeps the
    /// storage that kernels give back ([`return_workspace`](Self::return_workspace)) and lends it
    /// to the next one, so that kernels do not allocate. A kernel can be made while another one
    /// works (for the columns of a container on a page), so a service keeps more than one.
    fn take_workspace(&mut self) -> crate::Workspace {
        crate::Workspace::default()
    }

    /// Gives the storage of a kernel back when the kernel is dropped.
    fn return_workspace(&mut self, workspace: crate::Workspace) {
        let _ = workspace;
    }

    // The questions about a subtree. They are for a box whose content is laid out at a width that
    // is not the width of any box around it: the columns of a multi-column container, or the
    // table that continues on a page of another width. The box `root` is laid out on its own, as
    // the root of a formatting context, with the *content box* of `root` `inline` wide: its own
    // `width` (and `min-width` and `max-width`) do not apply, its padding and border are added
    // around the width, and percentages in its own padding refer to `inline`. Everything inside
    // it is laid out by the usual rules for that content width. The same arguments give the same
    // answers, and asking does not change what the other methods answer.

    /// The block size of the content box of `root` when its content box is `inline` wide.
    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64;

    /// The extent of a `Box` or a `Gap` that is inside `root`, when the content box of `root` is
    /// `inline` wide. `extent` answers for the same boxes on a page.
    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64;

    /// The lines of a paragraph that is inside `root`, when the content box of `root` is
    /// `inline` wide: the lines for the width and the indent that the paragraph is given there.
    /// `lines` answers for the same paragraphs on a page.
    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]>;

    /// [`variants`](Self::variants) for a paragraph that is inside `root`: the breakings for the
    /// width and the indent that the paragraph is given there.
    fn variants_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat], extra: u32) -> Vec<Rc<[ParLine]>> {
        let _ = extra;
        vec![self.lines_in(root, par, from, inline, room)]
    }

    /// [`lines_to`](Self::lines_to) for a paragraph that is inside `root`: the lines for the width
    /// and the indent that the paragraph is given there.
    fn lines_to_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, to: Cut, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let lines = self.lines_in(root, par, from, inline, room);
        match lines.iter().position(|line| line.end == to) {
            Some(index) => Rc::from(&lines[..=index]),
            None => panic!("this layout service cannot break a paragraph at {to:?}"),
        }
    }

    /// The ways that a fragment of a container that starts at `from` (`None`: at its start) can
    /// end on a page or in a column where it is laid out in `scope` and has this `room`.
    /// The fragments are listed in the order of growing content. A fragment that has an `end` goes
    /// on on the next page, and a fragment without one is the end of the container. If
    /// nothing fits, the fragment is the least that can be placed, and it is taller than the
    /// room. On the [last](Room::last) page, one of the fragments is the end of the container, however
    /// tall it is. The same arguments give the same fragments.
    ///
    /// A service that has no containers is not asked.
    fn fragment(
        &mut self,
        container: BoxRef,
        from: Option<ContainerCut>,
        scope: Scope,
        room: Room,
    ) -> Rc<[Fragment]> {
        let _ = (container, from, scope, room);
        panic!("the layout service has no containers")
    }
}

/// A layout service that is backed by a galley: the document laid out once, at one width. The
/// extents are what the layout of the galley has computed, whatever the width of the page. The
/// cut of a paragraph is the number of the line that follows it.
///
/// The answers for a subtree are the same whatever the width: the service has one layout only.
#[derive(Debug, Default, Clone)]
pub struct GalleyService {
    nodes: Vec<f64>,
    paragraphs: Vec<Vec<f64>>,
    /// The limits of the lines that end in a hyphen, for the paragraphs that have some (by line).
    hyphens: std::collections::HashMap<u32, Vec<HyphenLimit>>,
    /// The extent of the content of every box that can be a subtree root.
    boxes: Vec<f64>,
    containers: Vec<GalleyContainer>,
    /// The cuts of the rows.
    cut_lists: CutLists,
    /// The fragments of the containers that were asked for: containers in containers are asked about again and
    /// again.
    fragments: rustc_hash::FxHashMap<FragmentKey, Rc<[Fragment]>>,
    /// How much less room than there is on the page the fragments of a row are made for as well, that start
    /// the row: the ways to end the page earlier. It is to be set before anything is asked.
    pub earlier: Vec<f64>,
    /// The extent of every float.
    floats: Vec<f64>,
    /// The floats beside the text and the boxes that are placed by them: whether each clears the ones in
    /// front of it.
    beside: Vec<bool>,
    /// Whether the columns of the fragments of the containers are filled in turn
    /// ([`Columns::in_turn`]).
    pub in_turn: bool,
}

/// What the fragments of a container of a galley depend on: the container, where the fragment starts, the width, the
/// two heights of the room and its flags, and whether the columns are filled in turn.
type FragmentKey = (BoxRef, Option<ContainerCut>, u32, [u64; 2], [bool; 3]);

/// A container of a galley.
#[derive(Debug, Clone)]
enum GalleyContainer {
    Columns(GalleyColumns),
    /// The containers that are the lanes of a row, and the places to break at in it.
    Row(Vec<BoxRef>, Places),
}

impl GalleyContainer {
    /// The number of items that it has in the cuts of what it is in.
    fn len(&self) -> u32 {
        match self {
            GalleyContainer::Columns(columns) => columns.numbering.len(),
            GalleyContainer::Row(..) => 1,
        }
    }

    fn places(&self) -> &Places {
        match self {
            GalleyContainer::Columns(columns) => &columns.places,
            GalleyContainer::Row(_, places) => places,
        }
    }
}

/// A multi-column container with a flow of its own.
#[derive(Debug, Clone)]
struct GalleyColumns {
    items: Vec<Item>,
    repeats: Vec<Repeat>,
    numbering: Numbering,
    places: Places,
    columns: usize,
    fill: ColumnFill,
    /// The padding and the border at the top and the bottom.
    edges: (f64, f64),
}

impl GalleyService {
    pub fn add_node(&mut self, extent: f64) -> NodeRef {
        self.nodes.push(extent);
        NodeRef(self.nodes.len() as u32 - 1)
    }

    /// A box that can be asked about as the root of a subtree, with the extent of its content.
    pub fn add_box(&mut self, content_extent: f64) -> BoxRef {
        self.boxes.push(content_extent);
        BoxRef(self.boxes.len() as u32 - 1)
    }

    /// A container. Its content is made of the items of this service. The box that is returned is
    /// asked for by the item of the container.
    pub fn add_container(&mut self, items: Vec<Item>, columns: usize, fill: ColumnFill, edges: (f64, f64)) -> BoxRef {
        let numbering = Numbering::new(&items, |inner| self.containers[inner.0 as usize].len());
        let last_cut = |par: ParId| self.paragraphs[par.0 as usize].len() as u32;
        let places = Places::new(&items, last_cut, |inner| self.containers[inner.0 as usize].places());
        let container = GalleyColumns { items, repeats: vec![], numbering, places, columns, fill, edges };
        self.containers.push(GalleyContainer::Columns(container));
        BoxRef(self.containers.len() as u32 - 1)
    }

    /// A row, whose lanes are containers of this service.
    pub fn add_row(&mut self, lanes: Vec<BoxRef>) -> BoxRef {
        let places = Places::of_row(lanes.iter().map(|lane| self.containers[lane.0 as usize].places()));
        self.containers.push(GalleyContainer::Row(lanes, places));
        BoxRef(self.containers.len() as u32 - 1)
    }

    /// The lanes of a container, if it is a row.
    pub fn lanes(&self, container: BoxRef) -> Option<&[BoxRef]> {
        match &self.containers[container.0 as usize] {
            GalleyContainer::Columns(_) => None,
            GalleyContainer::Row(lanes, _) => Some(lanes),
        }
    }

    /// How far the lanes of a row have come at a cut of it (`None`: at its start).
    pub fn lane_cuts(&self, row: BoxRef, cut: Option<ContainerCut>) -> Vec<LaneCut> {
        match cut.and_then(|cut| cut.lanes) {
            Some(list) => self.cut_lists.get(list).to_vec(),
            None => vec![LaneCut::Start; self.lanes(row).expect("the container is a row").len()],
        }
    }

    /// The places to break at in a container.
    pub fn places(&self, container: BoxRef) -> &Places {
        self.containers[container.0 as usize].places()
    }

    fn columns(&self, container: BoxRef) -> &GalleyColumns {
        match &self.containers[container.0 as usize] {
            GalleyContainer::Columns(columns) => columns,
            GalleyContainer::Row(..) => panic!("a row has no columns"),
        }
    }

    /// The fragments of a row, in the order of growing content.
    fn row_fragments(&mut self, row: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Rc<[Fragment]> {
        let lanes = self.lanes(row).expect("the container is a row").to_vec();
        let start = self.lane_cuts(row, from);
        let less: Vec<f64> = self.earlier.iter().copied().filter(|_| from.is_none() && !room.last).chain([0.0]).collect();
        let places: Vec<Places> = lanes.iter().map(|&lane| self.places(lane).clone()).collect();
        let (mut filled, mut found) = (RowFill::default(), Vec::<Fragment>::new());
        for less in less {
            let room = room.with_available(room.available - less);
            fill_row(&start, room, |lane, from| self.fragment(lanes[lane], from, scope, room)[0], &mut filled);
            let fragment = filled.fragment(&mut self.cut_lists, &places);
            // (one that is too high is only there if there is no other)
            if (less == 0.0 || fragment.used <= room.available) && !found.iter().any(|other| other.end == fragment.end) {
                found.push(fragment);
            }
        }
        found.into()
    }

    /// The content of every container, in the order that they were added: the ones in a container are in
    /// front of it.
    #[cfg(test)]
    pub(crate) fn container_items(&self) -> impl Iterator<Item = &[Item]> {
        self.containers.iter().map(|container| match container {
            GalleyContainer::Columns(columns) => &columns.items[..],
            GalleyContainer::Row(..) => &[],
        })
    }

    /// The numbers of the items of a container in its cuts.
    pub fn numbering(&self, container: BoxRef) -> &Numbering {
        &self.columns(container).numbering
    }

    /// A float with the extent that it takes on a page.
    pub fn add_float(&mut self, extent: f64) -> BoxRef {
        self.floats.push(extent);
        BoxRef(self.floats.len() as u32 - 1)
    }

    pub fn add_paragraph(&mut self, line_extents: Vec<f64>) -> ParId {
        self.paragraphs.push(line_extents);
        ParId(self.paragraphs.len() as u32 - 1)
    }

    /// The content of a container and the columns of its fragment that starts at `from`, for the `room` on
    /// its page.
    pub(crate) fn plan_of(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Vec<Item>, crate::FragmentPlan) {
        let GalleyColumns { items, repeats, numbering, columns, fill, edges, .. } = self.columns(container).clone();
        let bottom = edges.1 as f32;
        let available = (room.available - if from.is_none() { edges.0 } else { 0.0 }) as f32;
        let mut plan = crate::FragmentPlan::default();
        let mut choose = |of_columns: ColumnRoom| {
            let content = Content { items: &items, repeats: &repeats, numbering: &numbering };
            let columns = Columns { count: columns, inline: scope.inline, fill, in_turn: self.in_turn, footnote_area: None };
            plan_columns(self, content, columns, from, of_columns, crate::Variants::default(), &mut plan);
            plan.end.is_none()
        };
        // (the bottom edge is only known to be there once the container ends)
        let ended = choose(ColumnRoom::Fragment { available, fresh: room.fresh as f32, bottom, page_breaks: room.page_breaks });
        if !ended && room.last {
            choose(ColumnRoom::Fixed(available - bottom));
        }
        (items, plan)
    }

    /// The limits that the lines of a paragraph have (`HyphenLimit::None` for the lines after the
    /// last one given): where a line ends in a hyphen.
    pub fn set_hyphens(&mut self, par: ParId, limits: Vec<HyphenLimit>) {
        self.hyphens.insert(par.0, limits);
    }
}

impl LayoutService for GalleyService {
    fn extent(&mut self, node: NodeRef, _page_inline: f32) -> f64 {
        self.nodes[node.0 as usize]
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, _page_inline: f32, _room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let first = from.map_or(0, |cut| cut.0 as usize);
        self.paragraphs[par.0 as usize]
            .iter()
            .enumerate()
            .skip(first)
            .map(|(line, &extent)| ParLine {
                hyphen_limit: self
                    .hyphens
                    .get(&par.0)
                    .and_then(|limits| limits.get(line))
                    .copied()
                    .unwrap_or(HyphenLimit::None),
                demerits: 0.0,
                badness: 0.0,
                extent,
                end: Cut(line as u32 + 1),
            })
            .collect()
    }

    fn place_float(&mut self, scope: Scope, node: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedFloat {
        // (the floats are as wide as they like: all of them have room beside each other)
        let top = self.place_box(scope, node, placed, at).top.max(placed.last().map_or(at, |float| float.top));
        PlacedFloat { node, left: 0.0, right: 0.0, top, bottom: top }
    }

    fn place_box(&mut self, _scope: Scope, node: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedBox {
        let clears = self.beside[node.0 as usize];
        let top = placed.iter().filter(|_| clears).map(|float| float.bottom).fold(at, f64::max);
        PlacedBox { top, inline: None, no_room: false }
    }

    fn float_extent(&mut self, float: BoxRef, _page_inline: f32) -> f64 {
        self.floats[float.0 as usize]
    }

    fn content_extent(&mut self, root: BoxRef, _inline: f32) -> f64 {
        self.boxes[root.0 as usize]
    }

    fn extent_in(&mut self, _root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        self.extent(node, inline)
    }

    fn lines_in(&mut self, _root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.lines(par, from, inline, room)
    }

    fn fragment(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Rc<[Fragment]> {
        let flags = [room.last, room.page_breaks, self.in_turn];
        let key = (container, from, scope.inline.to_bits(), [room.available, room.fresh].map(f64::to_bits), flags);
        if let Some(found) = self.fragments.get(&key) {
            return found.clone();
        }
        let found = if self.lanes(container).is_some() {
            self.row_fragments(container, from, scope, room)
        } else {
            Rc::from([self.columns_fragment(container, from, scope, room)])
        };
        self.fragments.insert(key, found.clone());
        found
    }
}

impl GalleyService {
    /// The fragment of a container with columns.
    fn columns_fragment(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Fragment {
        let (_, plan) = self.plan_of(container, from, scope, room);
        let (top, bottom) = self.columns(container).edges;
        let (top, bottom) = (if from.is_none() { top } else { 0.0 }, if plan.end.is_none() { bottom } else { 0.0 });
        Fragment {
            end: plan.end,
            used: f64::from(plan.height) + top + bottom,
            end_kind: plan.end_kind,
            end_level: plan.end_level,
            floats_left: plan.floats_left,
            orphan_violation: plan.orphan_violation,
            widow_violation: plan.widow_violation,
            avoid_violation: plan.avoid_violation,
            footnotes: plan.footnotes,
        }
    }
}

/// Builds a flow together with the service for it.
#[derive(Debug, Default, Clone)]
pub struct GalleyFlow {
    items: Vec<Item>,
    service: GalleyService,
}

impl GalleyFlow {
    pub fn new() -> Self {
        Self::default()
    }

    /// The number of items so far.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The number of floats, with the ones of the containers.
    #[cfg(test)]
    pub(crate) fn floats(&self) -> usize {
        self.service.floats.len()
    }

    /// A box that cannot be split.
    pub fn content(&mut self, extent: f64) -> &mut Self {
        let node = self.service.add_node(extent);
        self.items.push(Item::Box { node });
        self
    }

    pub fn gap(&mut self, extent: f64) -> &mut Self {
        let node = self.service.add_node(extent);
        self.items.push(Item::Gap { node });
        self
    }

    /// A float beside the text: `extent` high, with a margin at its bottom, below the floats in front
    /// of it if it `clears` them.
    pub fn beside(&mut self, clears: bool, extent: f64, margin: f64) -> &mut Self {
        let node = self.add_beside(clears);
        let gap = self.service.add_node(0.0);
        self.items.push(Item::FloatStart { node, gap });
        self.content(extent).gap(margin);
        self.items.push(Item::FloatEnd);
        self
    }

    /// The box that follows clears the floats beside the text.
    pub fn clear(&mut self) -> &mut Self {
        let node = self.add_beside(true);
        self.items.push(Item::Clear { node });
        self
    }

    fn add_beside(&mut self, clears: bool) -> BoxRef {
        self.service.beside.push(clears);
        BoxRef(self.service.beside.len() as u32 - 1)
    }

    /// A break between pages.
    pub fn break_(&mut self, kind: BreakKind) -> &mut Self {
        self.break_at(kind, BreakLevel::Page)
    }

    pub fn break_at(&mut self, kind: BreakKind, level: BreakLevel) -> &mut Self {
        self.items.push(Item::Break { kind, level });
        self
    }

    pub fn paragraph(
        &mut self,
        line_extents: &[f64],
        orphans: u32,
        widows: u32,
        avoid_inside: bool,
    ) -> &mut Self {
        let id = self.service.add_paragraph(line_extents.to_vec());
        self.items.push(Item::Paragraph {
            id,
            orphans,
            widows,
            avoid_inside,
        });
        self
    }

    /// A paragraph whose lines end in a hyphen where `limits` say (see [`ParLine::hyphen_limit`]).
    pub fn hyphenated_paragraph(
        &mut self,
        line_extents: &[f64],
        limits: &[HyphenLimit],
        orphans: u32,
        widows: u32,
    ) -> &mut Self {
        self.paragraph(line_extents, orphans, widows, false);
        let id = ParId(self.service.paragraphs.len() as u32 - 1);
        self.service.set_hyphens(id, limits.to_vec());
        self
    }

    /// A float: it takes `extent` on the page that has the place where it is called for.
    pub fn float(&mut self, extent: f64, side: crate::FloatSide) -> &mut Self {
        let node = self.service.add_float(extent);
        self.items.push(Item::Float { node, side });
        self
    }

    /// A container with `columns` columns. Its content is the flow `inner`, which has its own
    /// numbers of boxes and paragraphs, and can have containers. The breaks in it are the ones of its columns, and a break
    /// of the level `Page` in it ends a fragment. `edges` are the padding and the border at the
    /// top and at the bottom.
    pub fn container(&mut self, inner: GalleyFlow, columns: usize, fill: ColumnFill, edges: (f64, f64)) -> &mut Self {
        let node = self.take_in(inner, columns, fill, edges);
        self.items.push(Item::Container { node, avoid_inside: false });
        self
    }

    /// A row: the flows `lanes` are beside each other, and each is split on its own. `edges` are the padding and
    /// the border at the top and at the bottom of each.
    pub fn row(&mut self, lanes: Vec<GalleyFlow>, edges: (f64, f64)) -> &mut Self {
        let lanes = lanes.into_iter().map(|lane| self.take_in(lane, 1, ColumnFill::Auto, edges)).collect();
        let node = self.service.add_row(lanes);
        self.items.push(Item::Container { node, avoid_inside: false });
        self
    }

    /// Rows can end the page that they start on earlier: see [`GalleyService::earlier`].
    pub fn earlier(&mut self, less: &[f64]) -> &mut Self {
        self.service.earlier = less.to_vec();
        self
    }

    /// Adds a container that has the flow `inner` to the service.
    fn take_in(&mut self, inner: GalleyFlow, columns: usize, fill: ColumnFill, edges: (f64, f64)) -> BoxRef {
        let nodes = self.service.nodes.len() as u32;
        let paragraphs = self.service.paragraphs.len() as u32;
        let floats = self.service.floats.len() as u32;
        let containers = self.service.containers.len() as u32;
        self.service.nodes.extend(inner.service.nodes);
        self.service.paragraphs.extend(inner.service.paragraphs);
        self.service.floats.extend(inner.service.floats);
        self.service.hyphens.extend(inner.service.hyphens.into_iter().map(|(id, limits)| (id + paragraphs, limits)));
        let moved = |items: Vec<Item>| -> Vec<Item> {
            items
                .into_iter()
                .map(|item| match item {
                    Item::Box { node } => Item::Box { node: NodeRef(node.0 + nodes) },
                    Item::Gap { node } => Item::Gap { node: NodeRef(node.0 + nodes) },
                    Item::Paragraph { id, orphans, widows, avoid_inside } => {
                        Item::Paragraph { id: ParId(id.0 + paragraphs), orphans, widows, avoid_inside }
                    }
                    Item::Float { node, side } => Item::Float { node: BoxRef(node.0 + floats), side },
                    Item::Break { .. } => item,
                    Item::Container { node, avoid_inside } => Item::Container { node: BoxRef(node.0 + containers), avoid_inside },
                    _ => panic!("a float beside the text is not in a container"),
                })
                .collect()
        };
        // (the containers in it come first)
        for container in inner.service.containers {
            match container {
                GalleyContainer::Columns(GalleyColumns { items, columns, fill, edges, .. }) => {
                    self.service.add_container(moved(items), columns, fill, edges)
                }
                GalleyContainer::Row(lanes, _) => {
                    self.service.add_row(lanes.into_iter().map(|lane| BoxRef(lane.0 + containers)).collect())
                }
            };
        }
        self.service.add_container(moved(inner.items), columns, fill, edges)
    }

    pub fn finish(self, pages: PageTable) -> (Problem, GalleyService) {
        (Problem::new(pages, self.items), self.service)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_galley_answers_for_a_subtree_with_what_it_has_whatever_the_width() {
        let mut flow = GalleyFlow::new();
        flow.content(30.0).paragraph(&[10.0, 12.0, 14.0], 2, 2, false);
        let (_, mut service) = flow.finish(PageTable::uniform(Default::default()));
        let root = service.add_box(36.0);
        for inline in [100.0, 250.0] {
            assert_eq!(service.content_extent(root, inline), 36.0);
            assert_eq!(service.extent_in(root, NodeRef(0), inline), 30.0);
            let lines = service.lines_in(root, ParId(0), Some(Cut(1)), inline, &[]);
            assert_eq!(lines.iter().map(|line| line.extent).collect::<Vec<_>>(), [12.0, 14.0]);
            assert_eq!(lines[0].end, Cut(2));
            assert_eq!(lines, service.lines(ParId(0), Some(Cut(1)), inline, &[]));
        }
        // a second box has an extent of its own
        let other = service.add_box(5.0);
        assert_ne!(other, root);
        assert_eq!(service.content_extent(other, 100.0), 5.0);
        assert_eq!(service.content_extent(root, 100.0), 36.0);
    }
}
