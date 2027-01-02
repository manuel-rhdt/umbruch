use super::components::{self, EntityHrefs, Hyperlink, Hyperlinks, Paragraph, PlacedColorGlyph, TextOperator, take_color_glyphs};
use crate::tagging::{ContentTag, StructNodeId, StructureTree};
use super::{
    FontMap,
    text::{Font, font::{Fixed, GlyphIndex}},
};
use crate::style::properties::computed::{ComputedValues, PixelLength as Px, PaintColor, TextAlign};
use crate::style::properties::specified::{Direction, LineBreak, LineBreakRules, UnicodeBidi, WhiteSpace, WordBreak};

use crate::display_list::Rect;
use crate::layout::text::{
    hyphen_character, is_invisible_formatting, segment_break, shape_in_context_into, shape_hyphenated_into, shape_with_levels_into, with_shaped,
    with_shaped_hyphenated,
};

use components::{GlyphRange, GraphicsOp, IntrinsicSize, KernedGlyph, PieceKind, Position, TextOps};
use hyphenation::{Hyphenator, Language, Load, Standard};
use lemon_pdf::font::FontUnit;
use specs::storage::GenericReadStorage;
use specs::{Component, DenseVecStorage, Entity};
use specs::{Entities, Join, Read, ReadStorage, System, Write, WriteStorage};

use super::text::autospace::{self, Autospace};
use super::writing_mode::Flow;
use umbruch_paginate::paragraph::LineStart;
use std::collections::{BTreeMap, HashMap};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// The lines whose content is longer than the line box, with the area of that content: a part of
/// the scrollable overflow area of the boxes that they are in.
#[derive(Debug, Default)]
pub struct LineOverflow(pub rustc_hash::FxHashMap<Entity, Rect>);

/// What may hang at a break point (`hanging-punctuation`), as the width of the glyph.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct Hang {
    /// For the first break point: the opening bracket or quote at the start of the paragraph,
    /// which `first` lets hang.
    pub start: Px,
    /// The stop, comma or hyphen at the end of a line that ends at the break point, which
    /// `force-end` and `allow-end` let hang.
    pub end: Px,
    /// For the last break point: the closing bracket or quote at the end of the paragraph, which
    /// `last` lets hang.
    pub closing: Px,
    /// `text-spacing-trim`: how much of the line that starts at this break point `trim-start`
    /// and `trim-both` trim, the blank half of a fullwidth opening bracket that starts the line.
    pub trim_start: Px,
    /// `text-spacing-trim`: how much of the line that ends at this break point is trimmed, the
    /// blank half of the fullwidth closing bracket, stop or comma that ends it.
    pub trim_end: Px,
}

/// The `letter-spacing` that is on the outer side of the characters next to a break point: a line
/// that starts or ends there does not have it (CSS Text 3, 7.2).
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct EdgeSpacing {
    /// Of the last character in front of the break, and where that is, as the index of its element
    /// and its byte offset.
    pub end: Px,
    end_place: (usize, usize),
    /// Of the first character behind the break.
    pub start: Px,
    start_place: (usize, usize),
}

#[derive(Debug, Copy, Clone)]
pub struct Line {
    /// How much of the line hangs outside of it at its start and at its end.
    pub hang: (Px, Px),
    pub height: Px,
    pub baseline: Px,
    pub from_break: usize,
    pub to_break: usize,
    /// The `text-indent` in front of the line, which its tab stops count from.
    pub indent: Px,
    pub entity: Entity,
}

/// A formula of a paragraph that can continue on another line.
#[derive(Debug, Clone)]
pub struct Formula {
    /// The index of the formula in `InlineFormattingContext::elements`.
    pub element: u32,
    /// The pieces between the places where it can break. The `char_index` of a break point in the
    /// formula is the number of runs in front of it.
    pub runs: Vec<FormulaRun>,
}

#[derive(Debug, Copy, Clone)]
pub struct FormulaRun {
    /// Where the run starts and ends in the formula, without the space that a break drops. These
    /// are the places of the break points, so that a part is as wide as its line was measured.
    start: Px,
    end: Px,
    ascent: f32,
    descent: f32,
}

/// The size of a part of a formula.
#[derive(Debug, Copy, Clone)]
struct FormulaPart {
    width: Px,
    height: Px,
    baseline: Px,
}

/// A line computed by [`InlineFormattingContext::compute_lines`], which has no entity yet.
#[derive(Debug, Copy, Clone)]
pub struct MeasuredLine {
    /// How much of the line hangs outside of it at its start and at its end.
    pub hang: (Px, Px),
    pub height: Px,
    pub baseline: Px,
    pub from_break: usize,
    pub to_break: usize,
    /// The `text-indent` in front of the line.
    pub indent: Px,
    /// How the line fits (`umbruch_paginate::paragraph::LineStart::fitness`): the breaking of the
    /// rest of the paragraph after it counts lines that are far apart in it.
    pub fitness: u8,
    /// The demerits of the line as the breaker counts them (`BrokenLine::demerits`).
    pub demerits: f64,
    /// The badness of the line (`BrokenLine::badness`).
    pub badness: f64,
}

#[derive(Debug, Clone)]
pub struct InlineFormattingContext {
    pub text_align: crate::style::properties::specified::TextAlign,
    /// `hanging` and `each-line` of `text-indent`.
    pub hanging_indent: bool,
    pub indent_each_line: bool,
    /// Whether the paragraph is what goes on behind a block-level box in the same block container,
    /// so that its first line is not the first line of the container.
    pub continued: bool,
    /// `text-align-last`, if it is not `auto`.
    pub text_align_last: Option<crate::style::properties::specified::TextAlign>,
    pub elements: Vec<Entity>,
    /// Where the elements behind a forced break at the end of the paragraph start: empty inline
    /// boxes, which are on the last line for the links to them, but do not add to its height.
    pub behind_last_break: Option<usize>,
    /// Where the break points of the paragraph are in the [`BreakPointStore`] of the world. The
    /// methods that need them are those of [`InlineView`] (see [`view`](Self::view)).
    pub break_points: BreakRange,
    /// The no-break spaces where lines wrap, by advance: justification stretches and shrinks
    /// them like the spaces of the break points, but a line cannot break there.
    pub ties: Vec<Tie>,
    /// `hanging-punctuation` of the block.
    pub hanging: crate::style::properties::specified::HangingPunctuation,
    /// `text-spacing-trim` of the block.
    pub spacing_trim: crate::style::properties::specified::TextSpacingTrim,
    /// What may hang at every break point, if `hanging` is not `none` and the paragraph is
    /// laid out from left to right.
    pub hangs: Vec<Hang>,
    /// The letter spacing that the lines lose at every break point. Empty if there is none.
    pub edge_spacings: Vec<EdgeSpacing>,
    /// The spaces of `text-autospace`, by their places. They are in the advances, and the break points
    /// at such a space have it between the two lines.
    pub autospaces: Vec<super::text::autospace::Autospace>,
    /// The demerits that the last line of a paragraph has for following a line that ends in a
    /// hyphen, if `hyphenate-limit-last` asks for more than TeX's (`None`).
    pub final_hyphen_demerits: Option<f64>,
    /// The `leader()` placeholders of the paragraph, by advance: a line that has one is as wide
    /// as the paragraph, and the leader takes the room that is left on it.
    pub leaders: Vec<LeaderAt>,
    /// The tabs of the paragraph in order. They have no width in the advances: it depends on the
    /// line (see [`InlineView::tab_widths`]).
    pub tabs: Vec<Tab>,
    /// The formulas in `elements` that can break, in ascending order.
    pub formulas: Vec<Formula>,
    pub lines: Vec<Line>,
    /// The `inline-block` boxes in `elements` and the advance at which they start. Before the
    /// boxes are measured they have no width.
    pub atom_offsets: Vec<(Entity, Px)>,
    /// The indices into `elements` of the boxes of `atom_offsets`, in the same (ascending) order.
    pub atom_elements: Vec<u32>,
    /// The `direction` of the block: the base direction of the paragraph.
    pub direction: Direction,
    /// The flow of the lines: `writing-mode`.
    pub flow: super::writing_mode::Flow,
    /// Whether the base direction is found from the text (`unicode-bidi: plaintext`) instead of
    /// `direction`.
    pub plaintext: bool,
    /// Whether all of the text runs in `direction` (`unicode-bidi: bidi-override` or
    /// `isolate-override` of the block).
    pub bidi_override: bool,
    /// Whether the first line is right-to-left, set by `FindPossibleLineBreaks`. The lines behind a
    /// forced line break can have another direction: see [`InlineView::is_rtl_line`].
    pub base_rtl: bool,
    /// The directions of the lines behind the forced line breaks, set by `FindPossibleLineBreaks`.
    /// Empty if all lines have the one of the first line.
    pub later_paragraphs: Vec<super::bidi::ParagraphStart>,
    /// The runs of the paragraph with the same bidi embedding level in logical order, set by
    /// `FindPossibleLineBreaks`. Empty if all of the text is left-to-right.
    pub bidi_runs: Vec<BidiRun>,
    /// Where the ends of the inline boxes go in visual order. Empty if `bidi_runs` is.
    pub edge_places: Vec<super::bidi::EdgePlace>,
    /// The ascent and descent of the strut: a zero-width inline box with the block container's
    /// font and line height. Every line box starts with it (CSS 2.1 §10.8.1), so an empty line
    /// is exactly one line of the block's font tall.
    pub strut: (Px, Px),
    /// What the first lines of the paragraph give up to floats beside them: for every line, how
    /// far it starts from the start edge of the paragraph and how much narrower than the
    /// paragraph it is. The lines after these have the width of the paragraph. Set by the layout of
    /// the paragraph, from the floats in front of it (see `UmbruchTree::float_shape`); it is
    /// only for the lines from the start of the paragraph.
    pub shape: Vec<LineShape>,
    /// What the line breaker needs of the break points that does not depend on the width of the
    /// lines, made by the first breaking of the paragraph: the paragraph is broken again and
    /// again for different widths (by measuring and by pagination). Reset by
    /// `FindPossibleLineBreaks`, which makes the break points.
    breaking: std::sync::OnceLock<BreakingInput>,
    /// How the pages laid the paragraph out (see [`Written`]).
    pub written: Written,
    /// Whether the size of a box was found from the size of the content of the paragraph (it was
    /// measured for its min-content or max-content width, or shrunk to fit), so that the
    /// width of its lines can depend on its text.
    pub content_sized: bool,
}

/// How the pages laid a paragraph out, for a patch of its text (`super::patch_references`).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Written {
    /// It is not on the pages.
    #[default]
    Not,
    /// All of it on one page, in the way to break it with the least demerits, for a line width and
    /// its `text-indent`.
    Whole { line_width: f32, indent: f32 },
    /// In parts, or in another way, or more than once.
    Other,
}

/// The input of the line breaker that is the same for every width (see
/// `InlineFormattingContext::breaking`).
#[derive(Debug, Clone)]
struct BreakingInput {
    opportunities: Vec<umbruch_paginate::paragraph::BreakOpportunity>,
    /// The sums of the glue of the break points in front of each break point (and of all of them
    /// at the end).
    glue_prefix: Vec<umbruch_paginate::paragraph::GlueTotals>,
    /// The sums of the glue of the no-break spaces in front of each of them (and of all of them
    /// at the end).
    tie_prefix: Vec<umbruch_paginate::paragraph::GlueTotals>,
    /// The stretch at the end of a ragged line that ends at each break point: 2em of the font of
    /// the text there.
    ragged_stretch: Vec<f32>,
}

/// What a float beside a line takes of it: how far the line starts from the left edge of the
/// paragraph, and how much narrower the line is than the paragraph (the floats at the left and
/// the ones at the right).
#[derive(Debug, Copy, Clone, PartialEq, Default)]
pub struct LineShape {
    pub offset: Px,
    pub reduction: Px,
}

/// Shares a line's slack among its gaps. Rounding cumulative offsets keeps the
/// total adjustment equal to the slack even when a gap gets less than one subpixel.
#[derive(Clone, Copy)]
struct WordSpacing {
    slack: Px,
    gaps: i32,
}

impl WordSpacing {
    fn uniform(advance: Px) -> Self {
        Self { slack: advance, gaps: 1 }
    }

    fn before(self, gaps: usize) -> Px {
        self.slack.scale_ratio(gaps as i32, self.gaps)
    }
}

pub(super) fn centered_offset(available: Px, width: Px) -> Px {
    Px::from_subpixels((available - width).to_subpixels().div_euclid(2))
}

/// A part of the content of a paragraph with the same bidi embedding level, inside of one
/// element of an inline formatting context.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct BidiRun {
    /// The index of the element in `InlineFormattingContext::elements`.
    pub element: usize,
    /// The range of bytes in the text of the element (`0..0` for other elements).
    pub start: usize,
    pub end: usize,
    /// The embedding level; odd levels are right-to-left.
    pub level: u8,
    /// The advance (like the advances of the break points) at the start and end of the run.
    pub advance_start: Px,
    pub advance_end: Px,
}

/// A part of a line with one bidi embedding level: a range of the text of a text run, a range of
/// the runs of a [`Formula`], or another element (with an empty range).
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct LinePiece {
    /// The index of the element in `InlineFormattingContext::elements`.
    pub element: usize,
    pub start: usize,
    pub end: usize,
    pub level: u8,
    /// Whether the piece is the preserved spaces at the end of the line, which hang and are not
    /// stretched.
    pub end_space: bool,
}

impl LinePiece {
    pub fn is_rtl(&self) -> bool {
        self.level % 2 == 1
    }
}

impl BidiRun {
    pub fn is_rtl(&self) -> bool {
        self.level % 2 == 1
    }
}

impl InlineFormattingContext {
    pub fn new(
        elements: Vec<Entity>,
        style: &ComputedValues,
        strut: (Px, Px),
    ) -> Self {
        let justify_all = style.text.text_align == TextAlign::JustifyAll;
        InlineFormattingContext {
            text_align: if justify_all { TextAlign::Justify } else { style.text.text_align },
            hanging_indent: style.text.text_indent.hanging,
            indent_each_line: style.text.text_indent.each_line,
            continued: false,
            text_align_last: if justify_all { Some(TextAlign::Justify) } else { style.text.text_align_last.align() },
            final_hyphen_demerits: style.text.hyphenate_limit_last.final_hyphen_demerits(),
            hanging: style.text.hanging_punctuation,
            spacing_trim: style.text.text_spacing_trim,
            behind_last_break: None,
            hangs: vec![],
            edge_spacings: vec![],
            autospaces: vec![],
            elements,
            break_points: BreakRange::default(),
            ties: vec![],
            leaders: vec![],
            tabs: vec![],
            formulas: vec![],
            lines: vec![],
            atom_offsets: vec![],
            atom_elements: vec![],
            direction: style.text.direction,
            flow: style.text.writing_mode.into(),
            plaintext: style.box_.unicode_bidi == UnicodeBidi::Plaintext,
            bidi_override: matches!(style.box_.unicode_bidi, UnicodeBidi::BidiOverride | UnicodeBidi::IsolateOverride),
            base_rtl: style.text.direction == Direction::Rtl,
            later_paragraphs: vec![],
            bidi_runs: vec![],
            edge_places: vec![],
            strut,
            shape: vec![],
            breaking: std::sync::OnceLock::new(),
            written: Written::Not,
            content_sized: false,
        }
    }

    /// The paragraph with its break points, which are in `store`.
    pub fn view<'a>(&'a self, store: &'a BreakPointStore) -> InlineView<'a> {
        InlineView { context: self, break_points: store.of(self.break_points) }
    }

    /// Breaks the paragraph into lines using adjustment-ratio badness and breakpoint demerits,
    /// creates one entity per line and stores the lines in the context.
    #[allow(clippy::too_many_arguments)]
    pub fn break_lines(
        &mut self,
        break_points: &BreakPointStore,
        line_width: Px,
        indent: Px,
        entities: &Entities,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
    ) -> Result<(), String> {
        let lines = self.view(break_points).compute_lines(line_width, indent, text_runs, intrinsic_sizes, aligns)?;
        self.lines = lines
            .into_iter()
            .map(|line| Line {
                hang: line.hang,
                indent: line.indent,
                from_break: line.from_break,
                to_break: line.to_break,
                height: line.height,
                baseline: line.baseline,
                entity: entities.create(),
            })
            .collect();
        Ok(())
    }

    /// Adds lines that were computed for the paragraph, one entity for each. Returns the number
    /// of the first of them.
    pub fn push_lines(&mut self, lines: Vec<MeasuredLine>, entities: &Entities) -> usize {
        let first = self.lines.len();
        self.lines.extend(lines.into_iter().map(|line| Line {
            hang: line.hang,
            indent: line.indent,
            from_break: line.from_break,
            to_break: line.to_break,
            height: line.height,
            baseline: line.baseline,
            entity: entities.create(),
        }));
        first
    }
}

/// An [`InlineFormattingContext`] with its break points, which are in the [`BreakPointStore`] of
/// the world (see [`InlineFormattingContext::view`]). Dereferences to the context.
#[derive(Clone, Copy)]
pub struct InlineView<'a> {
    context: &'a InlineFormattingContext,
    pub break_points: &'a [BreakPoint],
}

/// A paragraph with a copy of its break points, outside of the [`BreakPointStore`]: what the
/// layout keeps of a paragraph while it changes it (the widths of its `inline-block` boxes, see
/// [`InlineFormattingContext::apply_atom_widths`]) to put it back afterwards, or to keep the
/// paragraph as it was changed.
#[derive(Debug, Clone)]
pub struct ParagraphCopy {
    pub context: InlineFormattingContext,
    pub break_points: Vec<BreakPoint>,
}

impl ParagraphCopy {
    pub fn of(context: &InlineFormattingContext, store: &BreakPointStore) -> Self {
        ParagraphCopy { context: context.clone(), break_points: store.of(context.break_points).to_vec() }
    }

    pub fn view(&self) -> InlineView<'_> {
        InlineView { context: &self.context, break_points: &self.break_points }
    }

    /// Makes `slot`, the paragraph that this is a copy of, what it was, with its break points in
    /// `store`.
    pub fn restore(&self, slot: &mut InlineFormattingContext, store: &mut BreakPointStore) {
        *slot = self.context.clone();
        store.of_mut(slot.break_points).copy_from_slice(&self.break_points);
    }
}

impl std::ops::Deref for InlineView<'_> {
    type Target = InlineFormattingContext;
    fn deref(&self) -> &InlineFormattingContext {
        self.context
    }
}

impl InlineView<'_> {
    /// The input of the line breaker that does not depend on the width of the lines.
    fn breaking_input(&self, text_runs: &ReadStorage<components::TextRun>) -> &BreakingInput {
        use umbruch_paginate::paragraph::{BreakOpportunity, GlueTotals};
        let prefix_sums = |glue: &mut dyn Iterator<Item = (Px, Px)>| {
            // (the iterators are maps of slices: their size hint is exact)
            let mut sums = Vec::with_capacity(glue.size_hint().0 + 1);
            sums.push(GlueTotals::default());
            for (stretch, shrink) in glue {
                let previous = *sums.last().unwrap();
                sums.push(GlueTotals {
                    stretch: previous.stretch + stretch.to_px_f64(),
                    shrink: previous.shrink + shrink.to_px_f64(),
                });
            }
            sums
        };
        self.breaking.get_or_init(|| BreakingInput {
            opportunities: self
                .break_points
                .iter()
                .map(|breakpoint| BreakOpportunity {
                    forced: breakpoint.forced(),
                    emergency: breakpoint.emergency() != EmergencyBreak::No,
                    hyphen: breakpoint.hyphen(),
                    penalty: breakpoint.penalty.into(),
                    final_hyphen_demerits: self.final_hyphen_demerits,
                })
                .collect(),
            glue_prefix: prefix_sums(&mut self.break_points.iter().map(|point| (point.glue_stretch, point.glue_shrink))),
            tie_prefix: prefix_sums(&mut self.ties.iter().map(|tie| (tie.stretch, tie.shrink))),
            ragged_stretch: self
                .break_points
                .iter()
                .map(|point| {
                    2.0 * text_runs.get(self.elements[point.element as usize]).map_or(16.0, |run| run.face.font_size.to_px())
                })
                .collect(),
        })
    }

    /// The letter spacing at the start and at the end of the line between two break points that is
    /// not a part of it.
    fn edge_spacing(&self, from_break: usize, to_break: usize) -> (Px, Px) {
        if self.edge_spacings.is_empty() {
            return (Px(0.0), Px(0.0));
        }
        let place = |point: &BreakPoint| (point.element as usize, point.char_index());
        let (from, to) = (&self.edge_spacings[from_break], &self.edge_spacings[to_break]);
        // (not of a character on another line, if this one is empty)
        let start = if from.start_place < place(&self.break_points[to_break]) { from.start } else { Px(0.0) };
        let end = if to.end_place >= place(&self.break_points[from_break]) { to.end } else { Px(0.0) };
        (start, end)
    }

    /// How much of the line between two break points hangs outside of it, at its start and at its
    /// end (`hanging-punctuation`), when `available` is the width of the line: the opening
    /// bracket or quote of the first line, and a stop, comma or hyphen at the end, which with
    /// `allow-end` only hangs if the line does not fit without it, and the closing bracket or
    /// quote of the last line. What hangs is not part of the line for fit, alignment and
    /// justification: the extent of a line is [`line_extent`](Self::line_extent).
    pub fn line_hang(&self, from_break: usize, to_break: usize, available: Px, indent: Px) -> (Px, Px) {
        use crate::style::properties::specified::{HangingEnd, TextSpacingTrim};
        // the preserved spaces in front of a forced break hang if they do not fit
        let content_width = self.content_width(from_break, to_break, indent);
        let end_space = self.end_space_inside(from_break, to_break, indent);
        let spaces_hang = |start: Px| {
            let overflow = content_width - start - available;
            overflow.max(Px(0.0)).min(end_space)
        };
        if self.hangs.is_empty() {
            return (Px(0.0), spaces_hang(Px(0.0)));
        }
        let hang_start = if from_break == 0 { self.hangs[0].start } else { Px(0.0) };
        // `text-spacing-trim` trims what is not trimmed in the text itself: the blank half of the
        // glyph that starts or ends a line. It is a part of what hangs, so that what hangs and
        // what is trimmed are not counted twice: the larger one counts.
        let first_line = from_break == 0 || self.break_points[from_break].forced();
        let trim_start =
            if self.spacing_trim.trims_line_start(first_line) { self.hangs[from_break].trim_start } else { Px(0.0) };
        let start = hang_start.max(trim_start);
        // (punctuation in front of spaces that stay is not at the end of the line)
        if end_space > Px(0.0) {
            return (start, spaces_hang(start));
        }
        let hang = self.hangs[to_break];
        let end = match self.hanging.end {
            HangingEnd::Force => hang.end,
            HangingEnd::Allow => {
                let natural = content_width - start;
                if natural > available { hang.end } else { Px(0.0) }
            }
            HangingEnd::None => Px(0.0),
        };
        let trim_end = match self.spacing_trim {
            TextSpacingTrim::TrimBoth => hang.trim_end,
            // (only if the line does not fit otherwise)
            TextSpacingTrim::Normal | TextSpacingTrim::SpaceFirst | TextSpacingTrim::TrimStart
                if hang.trim_end > Px(0.0) && content_width - start > available =>
            {
                hang.trim_end
            }
            _ => Px(0.0),
        };
        (start, (end + hang.closing).max(trim_end))
    }

    /// The extent of the line for fit, alignment and justification: the content without what
    /// hangs.
    pub fn line_extent(&self, line: &Line) -> Px {
        self.extent(line.from_break, line.to_break, line.hang, line.indent)
    }

    /// [`line_extent`](Self::line_extent) of the line between two break points.
    pub fn extent(&self, from_break: usize, to_break: usize, hang: (Px, Px), indent: Px) -> Px {
        self.content_width(from_break, to_break, indent) - hang.0 - hang.1
    }

    /// The tabs on the line between two break points and their widths: each ends at the next tab
    /// stop of the line, whose first content is `indent` behind its start. With whether a tab is
    /// one of the spaces at the end of the line that hang (if they do not fit, where the break is
    /// forced).
    fn tab_widths(&self, from_break: usize, to_break: usize, indent: Px) -> impl Iterator<Item = (&Tab, Px, bool)> {
        let tabs = if self.tabs.is_empty() {
            &[]
        } else {
            let index_of = |point: &BreakPoint| {
                let place = (point.element, point.char_index());
                self.tabs.partition_point(|tab| (tab.element, tab.char_index) < place)
            };
            let first = index_of(&self.break_points[from_break]);
            &self.tabs[first..index_of(&self.break_points[to_break]).max(first)]
        };
        let to = self.break_points[to_break];
        let ends_in_spaces = to.space() || to.forced() || to_break + 1 == self.break_points.len();
        let start = self.break_points[from_break].advance_after - indent + self.edge_spacing(from_break, to_break).0;
        let mut widths = Px(0.0);
        tabs.iter().map(move |tab| {
            let position = tab.advance - start + widths;
            let (at, interval) = (position.to_subpixels(), tab.stops.interval.to_subpixels());
            let width = if interval <= 0 {
                Px(0.0)
            } else {
                let mut width = interval - at.rem_euclid(interval);
                if width < tab.stops.narrowest.to_subpixels() {
                    width += interval;
                }
                Px::from_subpixels(width)
            };
            widths += width;
            (tab, width, tab.hangs && ends_in_spaces && tab.advance >= to.content_end())
        })
    }

    /// The width of the tabs that hang behind the line between two break points.
    fn hanging_tabs(&self, from_break: usize, to_break: usize, indent: Px) -> Px {
        self.tab_widths(from_break, to_break, indent)
            .filter(|&(_, _, hangs)| hangs)
            .fold(Px(0.0), |total, (_, width, _)| total + width)
    }

    /// The width of the preserved spaces and tabs at the end of the line that are a part of it and
    /// hang if they do not fit.
    fn end_space_inside(&self, from_break: usize, to_break: usize, indent: Px) -> Px {
        let to = self.break_points[to_break];
        let tabs = if to.space() { Px(0.0) } else { self.hanging_tabs(from_break, to_break, indent) };
        to.end_space_inside() + tabs
    }

    /// The last tab in the content of the line between two break points: justification only
    /// stretches what is behind it, so that the tabs stay at their stops.
    fn last_tab(&self, from_break: usize, to_break: usize) -> Option<&Tab> {
        self.tab_widths(from_break, to_break, Px(0.0)).filter(|&(_, _, hangs)| !hangs).last().map(|(tab, _, _)| tab)
    }

    /// Whether justification stretches the spaces (or the place between letters) of a break point
    /// on a line whose last tab is `tab`. (Spaces that start with a tab have no space that
    /// stretches there: the ones behind the tab are ties.)
    fn stretches(point: &BreakPoint, tab: Option<&Tab>) -> bool {
        (point.space() || point.inter_letter()) && tab.is_none_or(|tab| point.advance_before > tab.advance)
    }

    /// The ties between two places of a line whose last tab is `tab` that justification stretches.
    fn stretched_ties(&self, start: Px, end: Px, tab: Option<&Tab>) -> &[Tie] {
        let ties = self.ties_in(start, end);
        let Some(tab) = tab else { return ties };
        &ties[ties.partition_point(|tie| tie.advance < tab.advance)..]
    }

    /// Whether the base direction of a line is right-to-left.
    pub fn is_rtl_line(&self, line: &Line) -> bool {
        self.is_rtl_from(line.from_break)
    }

    /// Whether the base direction of the line that starts at a break point is right-to-left.
    fn is_rtl_from(&self, from_break: usize) -> bool {
        if self.later_paragraphs.is_empty() {
            return self.base_rtl;
        }
        let from = &self.break_points[from_break];
        let place = (from.element as usize, from.char_index());
        // (the start of the text and a `<br>` in front of it have the same place)
        let started = self.later_paragraphs.partition_point(|start| {
            let start = (start.element, start.char_index);
            start < place || start == place && from.forced()
        });
        started.checked_sub(1).map_or(self.base_rtl, |last| self.later_paragraphs[last].rtl)
    }

    /// `text-align` with `start` and `end` resolved for the direction of the line that starts at a
    /// break point.
    pub fn text_align_from(&self, from_break: usize) -> TextAlign {
        self.text_align.resolve(self.is_rtl_from(from_break))
    }

    /// Whether the line that ends at a break point is the last one of the paragraph or in front of
    /// a forced break.
    fn is_last_line(&self, to_break: usize) -> bool {
        to_break + 1 == self.break_points.len() || self.break_points[to_break].forced()
    }

    /// The alignment of the line between two break points, with `start` and `end` resolved:
    /// `text-align-last` for the last one. (Not if the line only `fits` with the spaces that
    /// justification shrinks.)
    pub fn line_align(&self, from_break: usize, to_break: usize, fits: bool) -> TextAlign {
        match self.text_align_last {
            Some(last) if self.is_last_line(to_break) && (fits || self.text_align != TextAlign::Justify) => {
                last.resolve(self.is_rtl_from(from_break))
            }
            _ => self.text_align_from(from_break),
        }
    }

    /// The extra space to share among the gaps of a justified line (all but the last line of a
    /// paragraph and the lines that end at a forced break, with `text-align: justify`), given
    /// the width of the line box. A line that is not stretched but too wide, because the line
    /// breaking let its spaces shrink to make it fit, shrinks its spaces too (a negative
    /// extra space).
    fn word_spacing(&self, line_num: usize, line_width: Px) -> WordSpacing {
        let line = &self.lines[line_num];
        let num_spaces = self.space_count(line.from_break, line.to_break);
        // (the room of a justified line that has a leader goes to the leader)
        let slack = line_width - self.line_extent(line);
        if self.line_align(line.from_break, line.to_break, slack >= Px::ZERO) != TextAlign::Justify
            || num_spaces == 0
            || self.leaders_on(line.from_break, line.to_break) > 0
        {
            return WordSpacing::uniform(Px::ZERO);
        }
        let stays = self.text_align_last.is_none() && (line_num == self.lines.len() - 1 || self.is_last_line(line.to_break));
        if slack < Px::ZERO {
            let from = self.break_points[line.from_break].advance_after;
            let to = self.break_points[line.to_break].content_end();
            let tab = self.last_tab(line.from_break, line.to_break);
            let shrink = self.break_points[line.from_break + 1..line.to_break]
                .iter()
                .filter(|point| Self::stretches(point, tab))
                .map(|point| point.glue_shrink)
                .chain(self.stretched_ties(from, to, tab).iter().map(|tie| tie.shrink))
                .fold(Px::ZERO, |total, shrink| total + shrink);
            if -slack > shrink {
                return WordSpacing::uniform(Px::ZERO);
            }
        }
        if stays && slack >= Px(0.0) {
            WordSpacing::uniform(Px::ZERO)
        } else {
            WordSpacing { slack, gaps: num_spaces as i32 }
        }
    }

    /// Where the content of a line starts in its line box. The line box of a justified line
    /// is as wide as the paragraph; a line that is not stretched (the last one) starts at the
    /// right in a right-to-left paragraph, and one that is too long sticks out at the left.
    fn line_start_offset(&self, line_num: usize, line_width: Px, word_spacing: WordSpacing) -> Px {
        let line = &self.lines[line_num];
        let extent = self.line_extent(line);
        if self.line_align(line.from_break, line.to_break, extent <= line_width) == TextAlign::Justify
            && word_spacing.slack == Px::ZERO
            && self.is_rtl_line(line)
            && self.leaders_on(line.from_break, line.to_break) == 0
        {
            line_width - extent
        } else {
            // (what hangs at the start of the line is outside of its box, and so are the spaces
            // that hang at the end of a line from right to left)
            let end = if self.is_rtl_line(line) { line.hang.1 } else { Px(0.0) };
            Px(0.0) - line.hang.0 - end
        }
    }

    /// The pieces of a line in logical order: the parts of its elements, split where the bidi
    /// embedding level changes. The whitespace at the end of the line is not part of them.
    pub fn line_pieces(
        &self,
        line: &Line,
        text_runs: &impl GenericReadStorage<Component = components::TextRun>,
    ) -> Vec<LinePiece> {
        let mut pieces = Vec::new();
        self.line_pieces_with_anchors(line, text_runs, |_| false, &mut pieces);
        pieces
    }

    /// The pieces of a line (see [`line_pieces`](Self::line_pieces)) in `pieces`, which keeps
    /// its room for the next line, with the empty text runs that `is_anchor`.
    fn line_pieces_with_anchors(
        &self,
        line: &Line,
        text_runs: &impl GenericReadStorage<Component = components::TextRun>,
        is_anchor: impl Fn(Entity) -> bool,
        pieces: &mut Vec<LinePiece>,
    ) {
        pieces.clear();
        let from_break = self.break_points[line.from_break];
        let to_break = self.break_points[line.to_break];
        let Some((first, last)) = self.element_span(from_break, to_break) else {
            return;
        };
        // whether a piece of the line has been pushed: the white space at the start of the line
        // is the one in front of the first piece, not that of every element that starts in white
        // space (`AAA <code>x</code> BBB`: only `AAA` is at the start).
        let mut starts_line = true;
        for element in first..=last {
            let entity = self.elements[element];
            // White space at the start of a line is removed when the element does not preserve
            // it (CSS Text 3, phase 2). Where the space is behind text that does (`pre-wrap`),
            // it sits in the piece of the element that follows, and that piece then begins with
            // the space: it is not drawn at the edge of the line.
            let mut collapsed_start = 0;
            if starts_line
                && from_break.forced()
                && element > 0
                && text_runs
                    .get(self.elements[element - 1])
                    .is_some_and(|run| run.white_space.preserves_spaces())
                && let Some(run) = text_runs.get(entity)
                // (a space of text that preserves its own is not removed)
                && !run.white_space.preserves_spaces()
            {
                collapsed_start = run.text.len() - run.text.trim_start_matches(is_breakable_space).len();
            }
            let runs_start = self.bidi_runs.partition_point(|run| run.element < element);
            let runs = self.bidi_runs[runs_start..]
                .iter()
                .take_while(|run| run.element == element);
            match text_runs.get(entity) {
                Some(text_run) => {
                    let start = if element == from_break.element as usize {
                        from_break.char_index()
                    } else {
                        0
                    }
                    // (the removed space is behind the end of the piece: it is not on the line)
                    .max(collapsed_start);
                    let end = if element == to_break.element as usize {
                        to_break.char_index()
                    } else {
                        text_run.text.len()
                    };
                    if start >= end {
                        // (the hyphen of a soft hyphen that the text starts with has a piece)
                        let hyphenated = to_break.hyphen() && element == to_break.element as usize;
                        if hyphenated || text_run.text.is_empty() && is_anchor(entity) {
                            let level = pieces.last().map_or(u8::from(self.is_rtl_line(line)), |piece: &LinePiece| piece.level);
                            pieces.push(LinePiece { element, start, end, level, end_space: false });
                        }
                        continue;
                    }
                    starts_line = false;
                    if self.bidi_runs.is_empty() {
                        pieces.push(LinePiece {
                            element,
                            start,
                            end,
                            level: 0,
                            end_space: false,
                        });
                        continue;
                    }
                    for run in runs {
                        let (start, end) = (run.start.max(start), run.end.min(end));
                        if start < end {
                            pieces.push(LinePiece {
                                element,
                                start,
                                end,
                                level: run.level,
                                end_space: false,
                            });
                        }
                    }
                }
                None => {
                    let level = runs.map(|run| run.level).next().unwrap_or(0);
                    let std::ops::Range { start, end } = self.formula_runs(element, from_break, to_break);
                    pieces.push(LinePiece {
                        element,
                        start,
                        end,
                        level,
                        end_space: false,
                    });
                }
            }
        }
        self.settle_end_spaces(line, text_runs, pieces);
    }

    /// Takes the white space at the end of a line out of its pieces: collapsible spaces are
    /// removed, and preserved ones get pieces of their own, which have the direction of the
    /// paragraph (UAX #9, L1).
    fn settle_end_spaces(
        &self,
        line: &Line,
        text_runs: &impl GenericReadStorage<Component = components::TextRun>,
        pieces: &mut Vec<LinePiece>,
    ) {
        // whether a space that stays is behind the ones that are looked at
        let mut kept_behind = false;
        let mut index = pieces.len();
        while let Some(at) = index.checked_sub(1) {
            index = at;
            let piece = pieces[at];
            let Some(run) = text_runs.get(self.elements[piece.element]) else { return };
            if run.bidi_control || piece.start == piece.end {
                continue;
            }
            // (`pre` text does not wrap: its spaces are like letters)
            if run.leader.is_some() || matches!(run.white_space, WhiteSpace::Pre | WhiteSpace::BreakSpaces) {
                return;
            }
            let text = &run.text[piece.start..piece.end];
            let content = piece.start + text.trim_end_matches(is_breakable_space).len();
            if content == piece.end {
                return;
            }
            let end = if kept_behind || run.white_space.preserves_spaces() {
                piece.end
            } else {
                piece.start + text.trim_end_matches(is_removed_at_line_end).len()
            };
            pieces[at].end = content;
            if content < end {
                kept_behind = true;
                let level = u8::from(self.is_rtl_line(line));
                if level == 1 && self.bidi_runs.is_empty() {
                    // (text without levels goes from left to right: here it is at the right of
                    // the spaces)
                    pieces[..=at].iter_mut().for_each(|piece| piece.level = 2);
                }
                pieces.insert(at + 1, LinePiece { element: piece.element, start: content, end, level, end_space: true });
            }
            if piece.start < content {
                return;
            }
            pieces.remove(at);
        }
    }

    /// The letter spacing that a line loses at its left and at its right edge.
    fn visual_edge_spacing(&self, line: &Line) -> (Px, Px) {
        let (start, end) = self.edge_spacing(line.from_break, line.to_break);
        if self.is_rtl_line(line) { (end, start) } else { (start, end) }
    }

    /// The pieces that lose the letter spacing at the left and at the right edge of a line, as
    /// indices into `pieces`, which are drawn in the order `order`.
    fn edge_pieces(
        &self,
        line: &Line,
        pieces: &[LinePiece],
        order: &[usize],
        text_runs: &impl GenericReadStorage<Component = components::TextRun>,
    ) -> (Option<usize>, Option<usize>) {
        if self.edge_spacing(line.from_break, line.to_break) == (Px(0.0), Px(0.0)) {
            return (None, None);
        }
        let to = &self.break_points[line.to_break];
        let has_text = |&&index: &&usize| {
            let piece = &pieces[index];
            text_runs.get(self.elements[piece.element]).is_some_and(|run| text_beside(run) || to.hyphen())
                && (piece.start < piece.end || to.hyphen() && piece.element == to.element as usize)
                && !(piece.end_space && to.space())
        };
        (order.iter().find(has_text).copied(), order.iter().rev().find(has_text).copied())
    }

    /// The white space at the end of `line` that is not on it because the line breaks there, or
    /// the new line that ends it: the element that it is in, where it starts in its text, and what
    /// it is: one space, or a new line for a `<br>` and a preserved new line. A break between two
    /// letters is nothing, and preserved spaces are on the line (see
    /// [`settle_end_spaces`](Self::settle_end_spaces)).
    fn line_separator<'t>(
        &self,
        line: &Line,
        text_runs: &'t impl GenericReadStorage<Component = components::TextRun>,
    ) -> Option<(usize, usize, &'t str)> {
        let from_break = self.break_points[line.from_break];
        let to_break = self.break_points[line.to_break];
        let element = to_break.element as usize;
        let run = text_runs.get(*self.elements.get(element)?).filter(|run| run.leader.is_none())?;
        if to_break.forced() {
            // (a piece of text that ends in the new line has it in its range)
            return Some((element, to_break.char_index(), "\n"));
        }
        if !to_break.space() || run.white_space.preserves_spaces() {
            return None;
        }
        let start = if from_break.element == to_break.element { from_break.char_index() } else { 0 };
        let text = run.text.get(start..to_break.char_index())?;
        let removed = text.len() - text.trim_end_matches(is_removed_at_line_end).len();
        (removed > 0).then(|| (element, to_break.char_index() - removed, " "))
    }

    /// The x offsets from the left edge of the line box of the `inline-block` boxes on a line of
    /// a paragraph with bidi runs, computed from the advances of the runs.
    fn visual_atom_offsets(&self, line_num: usize, line_width: Px) -> Vec<(Entity, Px)> {
        let line = &self.lines[line_num];
        let from = self.break_points[line.from_break];
        let to = self.break_points[line.to_break];
        let span = self.element_span(from, to);
        let word_spacing = self.word_spacing(line_num, line_width);
        let spaces = &self.break_points[line.from_break + 1..line.to_break];
        let tabs: Vec<(&Tab, Px, bool)> = self.tab_widths(line.from_break, line.to_break, line.indent).collect();
        let last_tab = self.last_tab(line.from_break, line.to_break);

        // the parts of the runs on the line in logical order as (run, width)
        let mut parts: Vec<(&BidiRun, Px, usize)> = self
            .bidi_runs
            .iter()
            .filter_map(|run| {
                let start = run.advance_start.max(from.advance_after);
                let end = run.advance_end.min(to.advance_before);
                let tabs = tabs
                    .iter()
                    .filter(|(tab, _, hangs)| {
                        tab.element as usize == run.element && (run.start..run.end).contains(&tab.char_index) && !(*hangs && to.space())
                    })
                    .fold(Px(0.0), |total, (_, width, _)| total + *width);
                if end <= start && tabs == Px(0.0) {
                    // a box without width is on the line that has it, like in `PlaceInlineBlocks`
                    let is_atom = self.atom_elements.binary_search(&(run.element as u32)).is_ok();
                    let on_line = span.is_some_and(|(first, last)| (first..=last).contains(&run.element));
                    return (is_atom && run.advance_start == run.advance_end && on_line).then_some((run, Px(0.0), 0));
                }
                let num_spaces = spaces
                    .iter()
                    .filter(|bp| {
                        Self::stretches(bp, last_tab)
                            && bp.advance_before >= start
                            && bp.advance_before < end
                    })
                    .count()
                    + self.stretched_ties(start, end, last_tab).len();
                Some((run, end - start + tabs, num_spaces))
            })
            .collect();
        if let Some(last) = parts.last_mut() {
            last.1 += to.hyphen_width();
        }

        let mut x = self.line_start_offset(line_num, line_width, word_spacing);
        let mut gaps_before = 0;
        let mut offsets = Vec::new();
        let mut order = Vec::new();
        super::bidi::visual_order_into(parts.len(), |index| parts[index].0.level, &mut order);
        super::bidi::place_edges(&mut order, &self.edge_places, |index| parts[index].0.element);
        let mut left_spacing = self.visual_edge_spacing(line).0;
        for index in order {
            let (run, width, gaps) = parts[index];
            if run.start == run.end {
                offsets.push((self.elements[run.element], x));
            } else if !self.edge_places.iter().any(|edge| edge.element == run.element) {
                // (the first text loses it)
                x -= std::mem::replace(&mut left_spacing, Px(0.0));
            }
            x += width + word_spacing.before(gaps_before + gaps) - word_spacing.before(gaps_before);
            gaps_before += gaps;
        }
        offsets
    }

    /// The `text-indent` of the line that starts at the break point `from`, if that of the paragraph
    /// is `indent`.
    ///
    /// https://www.w3.org/TR/css-text-3/#text-indent-property
    pub fn line_indent(&self, from: usize, indent: Px) -> Px {
        let indented = if from == 0 {
            !self.continued || self.indent_each_line
        } else {
            self.indent_each_line && self.break_points[from].forced()
        };
        if indented != self.hanging_indent { indent } else { Px(0.0) }
    }

    /// The `text-indent` of a line moves it away from the start edge: the left edge in
    /// left-to-right and the right edge in right-to-left lines. Returns the offset of the line box
    /// from the left edge.
    pub fn indent_offset(&self, line: &Line) -> Px {
        if self.is_rtl_line(line) { Px(0.0) } else { line.indent }
    }

    /// Breaks the paragraph into lines without storing them or creating entities for them, so
    /// that it can be used to measure the paragraph for a given line width.
    pub fn compute_lines(
        &self,
        line_width: Px,
        indent: Px,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
    ) -> Result<Vec<MeasuredLine>, String> {
        self.compute_lines_from(0, LineStart::DECENT, None, line_width, indent, text_runs, intrinsic_sizes, aligns)
    }

    /// Breaks the part of the paragraph that follows the break point `from` into lines. `indent` is
    /// the `text-indent` of the paragraph (see [`line_indent`](Self::line_indent)). `fitness` is that
    /// of the line that ends at `from`, which the breaker counts like a line in front of the first
    /// one in a paragraph (see [`MeasuredLine::fitness`]); it is not used at the start of the
    /// paragraph. If `until` is a break point, the part of the paragraph from `from` to it is
    /// broken: its last line ends there, and is a line like the others and not the last line
    /// of the paragraph.
    #[allow(clippy::too_many_arguments)]
    pub fn compute_lines_from(
        &self,
        from: usize,
        fitness: u8,
        until: Option<usize>,
        line_width: Px,
        indent: Px,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
    ) -> Result<Vec<MeasuredLine>, String> {
        let mut lines = Vec::new();
        self.compute_lines_into(from, fitness, until, line_width, indent, text_runs, intrinsic_sizes, aligns, &mut lines)?;
        Ok(lines)
    }

    /// The lines of [`compute_lines_from`](Self::compute_lines_from) in `lines`, which are
    /// cleared first and keep their room.
    #[allow(clippy::too_many_arguments)]
    pub fn compute_lines_into(
        &self,
        from: usize,
        fitness: u8,
        until: Option<usize>,
        line_width: Px,
        indent: Px,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
        lines: &mut Vec<MeasuredLine>,
    ) -> Result<(), String> {
        lines.clear();
        self.compute_variants_into(from, fitness, until, 0, line_width, indent, text_runs, intrinsic_sizes, aligns, lines, None)
    }

    /// The ways to break the part of the paragraph that [`compute_lines_from`] breaks: the optimum
    /// first, and then, if `extra` is not 0, the breakings with the least demerits for the
    /// numbers of lines that are up to `extra` fewer and more than the optimum has (see
    /// `umbruch_paginate::paragraph::break_paragraph`). The lines of the breakings are
    /// appended to `lines` one after the other, and where each of them ends in `lines` to `ends`.
    /// Without `ends`, only the optimum is.
    ///
    /// [`compute_lines_from`]: Self::compute_lines_from
    #[allow(clippy::too_many_arguments)]
    pub fn compute_variants_into(
        &self,
        from: usize,
        fitness: u8,
        until: Option<usize>,
        extra: u32,
        line_width: Px,
        indent: Px,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
        lines: &mut Vec<MeasuredLine>,
        mut ends: Option<&mut Vec<usize>>,
    ) -> Result<(), String> {
        let breakpoints = &self.break_points;
        // (one breaking without lines)
        let no_lines = |lines: &mut Vec<MeasuredLine>, ends: Option<&mut Vec<usize>>| {
            if let Some(ends) = ends {
                ends.push(lines.len());
            }
            Ok(())
        };
        if breakpoints.is_empty() || from >= breakpoints.len() {
            return no_lines(lines, ends);
        }
        // (a cut that is not inside the paragraph is the end of it)
        let until = until.filter(|&to| to + 1 < breakpoints.len());
        if until.is_some_and(|to| to <= from) {
            return no_lines(lines, ends);
        }
        if breakpoints.len() < 2 {
            return Err(format!(
                "inline context needs at least 2 break points, found {}",
                breakpoints.len()
            ));
        }

        let BreakingInput { opportunities, glue_prefix, tie_prefix, ragged_stretch } = self.breaking_input(text_runs);
        let justified = self.text_align == TextAlign::Justify;
        let metrics = |from: usize, to: usize| {
            let indent = self.line_indent(from, indent);
            let hang = self.line_hang(from, to, line_width - indent, indent);
            let natural_width = self.extent(from, to, hang, indent);
            // (what is in front of the last tab is not stretched)
            let tab = if justified { self.last_tab(from, to) } else { None };
            let start_glue = match tab {
                Some(tab) => {
                    let points = &breakpoints[from + 1..to];
                    glue_prefix[from + 1 + points.partition_point(|point| point.advance_before <= tab.advance)]
                }
                None => glue_prefix[from + 1],
            };
            let end_glue = glue_prefix[to];
            // Justified text stretches and shrinks its spaces. Ragged text has rigid spaces
            // and, like TeX's \raggedright, a finite stretch of 2em at the end of every line, so
            // lines are balanced by the same algorithm without ever being squeezed.
            let glue = if justified {
                // (and the no-break spaces of the line, which are not break points)
                let start = tab.map_or(breakpoints[from].advance_after, |tab| tab.advance);
                let (first_tie, last_tie) = self.tie_range(start, breakpoints[to].content_end());
                let (ties_start, ties_end) = (tie_prefix[first_tie], tie_prefix[last_tie]);
                umbruch_paginate::paragraph::GlueTotals {
                    stretch: end_glue.stretch - start_glue.stretch + (ties_end.stretch - ties_start.stretch),
                    shrink: end_glue.shrink - start_glue.shrink + (ties_end.shrink - ties_start.shrink),
                }
            } else {
                umbruch_paginate::paragraph::GlueTotals {
                    stretch: f64::from(ragged_stretch[to]),
                    shrink: 0.0,
                }
            };
            Some((natural_width.to_px_f64(), glue))
        };
        // (only the lines from the start of the paragraph have a shape: where a page cuts the
        // paragraph the floats are on the page before)
        let shape: &[LineShape] = if from == 0 { &self.shape } else { &[] };
        let width_of = |line: usize, at: usize| {
            let reduction = shape.get(line).map_or(Px::ZERO, |shape| shape.reduction);
            let indent = self.line_indent(at + from, indent);
            (line_width - indent - reduction).max(Px::ZERO).to_px_f64()
        };
        // the paragraph from the break point `from` on, which is the start of its first line; it
        // follows the line that ends there, which is hyphenated if the break is
        let start = if from == 0 {
            LineStart::PARAGRAPH
        } else {
            LineStart { fitness, hyphen: breakpoints[from].hyphen() }
        };
        let end = until.map_or(opportunities.len(), |to| to + 1);
        thread_local! {
            // (the breakings are turned into lines at once: one workspace serves every paragraph,
            // and it grows to what the largest one needs)
            static WORKSPACE: std::cell::Cell<umbruch_paginate::paragraph::SearchWorkspace> = Default::default();
        }
        let mut workspace = WORKSPACE.take();
        let mut line_metrics = |start: usize, end: usize| metrics(from + start, from + end);
        let mut width_of = width_of;
        while let Err(full) = umbruch_paginate::paragraph::break_paragraph(
            &opportunities[from..end],
            &mut line_metrics,
            &mut width_of,
            shape.len(),
            start,
            until.is_none(),
            extra,
            umbruch_paginate::paragraph::LineQuality::Settable,
            &mut workspace,
        ) {
            workspace.reserve(&full);
        }

        for broken in workspace.breakings().iter() {
            lines.extend(broken.iter().map(
                |&umbruch_paginate::paragraph::BrokenLine { from: line_from, to: line_to, fitness, demerits, badness }| {
                    let (window_from, window_to) = (from + line_from, from + line_to);
                    let (baseline, height) =
                        self.line_height(window_from, window_to, text_runs, intrinsic_sizes, aligns);
                    let indent = self.line_indent(window_from, indent);
                    // a line can have no height (see `line_height`)
                    MeasuredLine {
                        hang: self.line_hang(
                            window_from,
                            window_to,
                            line_width - indent,
                            indent,
                        ),
                        indent,
                        from_break: window_from,
                        to_break: window_to,
                        height,
                        baseline,
                        fitness,
                        demerits,
                        badness,
                    }
                },
            ));
            match ends.as_deref_mut() {
                Some(ends) => ends.push(lines.len()),
                None => break,
            }
        }
        WORKSPACE.set(workspace);
        Ok(())
    }

    /// The min-content and max-content width of the paragraph: the widest piece that cannot be
    /// broken, and the widest line that only breaks where a break is forced. `indent` is the
    /// `text-indent` of the paragraph.
    pub fn intrinsic_widths(&self, indent: Px) -> (Px, Px) {
        let breaks = &self.break_points;
        if breaks.len() < 2 {
            return (Px(0.0), Px(0.0));
        }
        let mut min = Px(0.0);
        let mut max = Px(0.0);
        let mut line_start = 0;
        // where the piece that is measured for the min-content width starts: the breaks that
        // `overflow-wrap: break-word` adds inside of words do not end a piece (`anywhere`'s do), nor
        // do those of formulas
        let mut piece_start = 0;
        for i in 1..breaks.len() {
            if breaks[i].ends_piece() {
                let piece_indent = self.line_indent(piece_start, indent);
                let content = self.content_width(piece_start, i, piece_indent) - self.end_space_inside(piece_start, i, piece_indent);
                min = min.max(content + piece_indent);
                piece_start = i;
            }
            if breaks[i].forced() || i == breaks.len() - 1 {
                let line_indent = self.line_indent(line_start, indent);
                max = max.max(self.content_width(line_start, i, line_indent) + line_indent);
                line_start = i;
            }
        }
        (min, max)
    }

    /// The width of the first piece of the paragraph that cannot be broken: a first line cannot
    /// be narrower than that, and a line beside a float that is narrower moves below the float.
    pub fn first_piece_width(&self) -> Px {
        let breaks = &self.break_points;
        (1..breaks.len())
            .find(|&i| breaks[i].ends_piece())
            .map_or(Px(0.0), |i| self.content_width(0, i, Px(0.0)) - self.end_space_inside(0, i, Px(0.0)))
    }

    /// The width of the content between two break points, of a line with the `text-indent`
    /// `indent`.
    pub fn content_width(&self, from_break: usize, to_break: usize, indent: Px) -> Px {
        let outside = self.break_points[to_break].space();
        let tabs = self
            .tab_widths(from_break, to_break, indent)
            .filter(|&(_, _, hangs)| !(hangs && outside))
            .fold(Px(0.0), |total, (_, width, _)| total + width);
        let (start, end) = self.edge_spacing(from_break, to_break);
        self.break_points[to_break].advance_before - self.break_points[from_break].advance_after - start - end
            + self.break_points[to_break].hyphen_width()
            + tabs
    }

    /// The gaps that justification stretches on the line between two break points: the spaces
    /// and inter-letter breaks inside it, and the no-break spaces.
    fn space_count(&self, from_break: usize, to_break: usize) -> usize {
        let (from, to) = (self.break_points[from_break], self.break_points[to_break]);
        let tab = self.last_tab(from_break, to_break);
        self.break_points[from_break + 1..to_break]
            .iter()
            .filter(|point| Self::stretches(point, tab))
            .count()
            + self.stretched_ties(from.advance_after, to.content_end(), tab).len()
    }

    /// The no-break spaces whose advance is in `start..end`.
    /// The `leader()` placeholders on the line between two break points.
    pub fn leaders_on(&self, from_break: usize, to_break: usize) -> usize {
        let (start, end) = (self.break_points[from_break].advance_after, self.break_points[to_break].advance_before);
        self.leaders.iter().filter(|leader| leader.advance >= start && leader.advance <= end).count()
    }

    fn ties_in(&self, start: Px, end: Px) -> &[Tie] {
        let (first, last) = self.tie_range(start, end);
        &self.ties[first..last]
    }

    /// The indices into `ties` of the first no-break space whose advance is in `start..end` and
    /// of the one behind the last.
    fn tie_range(&self, start: Px, end: Px) -> (usize, usize) {
        let first = self.ties.partition_point(|tie| tie.advance < start);
        let last = self.ties.partition_point(|tie| tie.advance < end).max(first);
        (first, last)
    }

    /// The `inter_letter` break points inside `piece` of a line, as byte offsets into the
    /// text of the piece.
    fn inter_letter_offsets(&self, line: &Line, piece: &LinePiece) -> Vec<usize> {
        self.break_points[line.from_break + 1..line.to_break]
            .iter()
            .filter(|point| {
                point.inter_letter()
                    && point.element as usize == piece.element
                    && piece.start < point.char_index()
                    && point.char_index() < piece.end
            })
            .map(|point| point.char_index() - piece.start)
            .collect()
    }

    /// The indices into `elements` of the first and the last element that have a part on the
    /// line between two break points, or `None` if there is none. A box is not on the line if
    /// the line starts behind it or ends in front of it.
    fn element_span(&self, from: BreakPoint, to: BreakPoint) -> Option<(usize, usize)> {
        let is_atom = |element: u32| self.atom_elements.binary_search(&element).is_ok();
        let mut start = from.element as usize;
        let mut end = to.element as usize;
        if is_atom(from.element) && from.char_index() >= ATOM_BREAK_AFTER {
            start += 1;
        }
        if is_atom(to.element) && to.char_index() == ATOM_BREAK_BEFORE {
            end = end.checked_sub(1)?;
        }
        (start <= end).then_some((start, end))
    }

    /// The runs of the [`Formula`] that is the element `element` that are on the line between two
    /// break points: none if it is not one.
    fn formula_runs(&self, element: usize, from: BreakPoint, to: BreakPoint) -> std::ops::Range<usize> {
        let Some(formula) = self.formula(element) else { return 0..0 };
        let start = if element == from.element as usize { from.char_index() } else { 0 };
        let end = if element == to.element as usize { to.char_index() } else { formula.runs.len() };
        start..end
    }

    /// The size of a part of the formula that is the element `element`. None for all of a formula,
    /// which is as big as its box, and for other elements. (Rounded like the size of a formula: its
    /// height, not its descent.)
    fn formula_part(&self, element: usize, runs: std::ops::Range<usize>) -> Option<FormulaPart> {
        let formula = self.formula(element).filter(|formula| runs.len() < formula.runs.len())?;
        let runs = &formula.runs[runs];
        let (first, last) = (runs.first()?, runs.last()?);
        let highest = |of: fn(&FormulaRun) -> f32| runs.iter().map(of).fold(f32::NEG_INFINITY, f32::max);
        let (ascent, descent) = (highest(|run| run.ascent), highest(|run| run.descent));
        Some(FormulaPart { width: last.end - first.start, height: Px(ascent + descent), baseline: Px(ascent) })
    }

    fn formula(&self, element: usize) -> Option<&Formula> {
        let index = self.formulas.binary_search_by_key(&element, |formula| formula.element as usize).ok()?;
        Some(&self.formulas[index])
    }

    /// The number of bytes of text and of elements on the lines from the break point `from_break`
    /// to `to_break`: what drawing them takes about (see `TextOps::reserve_for_text`).
    fn text_extent(
        &self,
        from_break: usize,
        to_break: usize,
        text_runs: &impl GenericReadStorage<Component = components::TextRun>,
    ) -> (usize, usize) {
        let (from, to) = (self.break_points[from_break], self.break_points[to_break]);
        let Some((first, last)) = self.element_span(from, to) else { return (0, 0) };
        let bytes = (first..=last)
            .filter_map(|element| {
                let run = text_runs.get(self.elements[element])?;
                let start = if element == from.element as usize { from.char_index() } else { 0 };
                let end = if element == to.element as usize { to.char_index() } else { run.text.len() };
                Some(end.min(run.text.len()).saturating_sub(start))
            })
            .sum();
        (bytes, last + 1 - first)
    }

    pub fn line_height(
        &self,
        from_index: usize,
        to_index: usize,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
    ) -> (Px, Px) {
        let from = self.break_points[from_index];
        let to = self.break_points[to_index];

        let mut span = self.element_span(from, to).map_or(0..0, |(start, end)| start..end + 1);
        if let Some(behind) = self.behind_last_break {
            span.end = span.end.min(behind);
        }

        let (mut max_ascent, mut max_descent) = self.strut;
        // the height that the boxes that are aligned with the top and the bottom of the line need
        let (mut need_top, mut need_bottom) = (Px(0.0), Px(0.0));
        for element in span {
            let ent = self.elements[element];
            let own = self
                .formula_part(element, self.formula_runs(element, from, to))
                .map(|part| (part.baseline, part.height - part.baseline))
                .or_else(|| own_extent(ent, text_runs, intrinsic_sizes));
            let Some(own) = own else {
                log::error!("cannot layout element (entity {}) in line (every inline element must have an intrinsic size)", ent.id());
                continue;
            };
            let placement = aligns
                .get(ent)
                .map_or(components::LinePlacement::Raise(Px(0.0)), |align| align.place(own));
            match placement {
                components::LinePlacement::Raise(raise) => {
                    max_ascent = max_ascent.max(own.0 + raise);
                    max_descent = max_descent.max(own.1 - raise);
                }
                components::LinePlacement::Top { ascent, descent, .. } => {
                    need_top = need_top.max(ascent + descent)
                }
                components::LinePlacement::Bottom { ascent, descent, .. } => {
                    need_bottom = need_bottom.max(ascent + descent)
                }
            }
        }
        // the line box is as high as the boxes that are aligned with its edges need; what is
        // missing is added below the baseline for the ones at the top and above it for the ones at
        // the bottom
        let need = need_top.max(need_bottom);
        if need > max_ascent + max_descent {
            let missing = need - (max_ascent + max_descent);
            if need_top >= need_bottom {
                max_descent += missing;
            } else {
                max_ascent += missing;
            }
        }

        // The line has no height if the font size and the line height of everything on it are
        // zero (`font-size: 0` is used for spacers). That is what browsers do too.
        (max_ascent, max_ascent + max_descent)
    }

    /// How much room there is with nothing in it at the bottom of a line that has only atomic boxes: it is there for the letters
    /// that go below the baseline, of which the line has none.
    pub fn blank_below(
        &self,
        line: &MeasuredLine,
        text_runs: &ReadStorage<components::TextRun>,
        intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
        aligns: &ReadStorage<components::VerticalAlignment>,
    ) -> Px {
        let (from, to) = (self.break_points[line.from_break], self.break_points[line.to_break]);
        let below = line.height - line.baseline;
        let mut lowest = None;
        for element in self.element_span(from, to).map_or(0..0, |(start, end)| start..end + 1) {
            let entity = self.elements[element];
            match text_runs.get(entity) {
                Some(run) if run.text.trim().is_empty() => continue,
                Some(_) => return Px(0.0),
                None => {}
            }
            let own = own_extent(entity, text_runs, intrinsic_sizes);
            let Some((own, components::LinePlacement::Raise(raise))) =
                own.map(|own| (own, aligns.get(entity).map_or(components::LinePlacement::Raise(Px(0.0)), |align| align.place(own))))
            else {
                return Px(0.0);
            };
            lowest = Some(lowest.unwrap_or(own.1 - raise).max(own.1 - raise));
        }
        lowest.map_or(Px(0.0), |lowest| (below - lowest).max(Px(0.0)))
    }
}

impl InlineFormattingContext {
    /// The paragraph, to be placed again.
    pub fn without_lines(&self) -> Self {
        Self { lines: vec![], written: Written::Not, ..self.clone() }
    }

    /// Takes the widths of the `inline-block` boxes into account, which were not known when the
    /// break points were found. Must be called once with the widths of all boxes of
    /// `atom_offsets`.
    pub fn apply_atom_widths(&mut self, break_points: &mut BreakPointStore, widths: &HashMap<Entity, Px>) {
        // the boxes that have a width, by element, and the sum of the widths of the boxes in
        // front of each of them (and of all of them at the end)
        let atoms: Vec<(u32, Px)> = self
            .atom_offsets
            .iter()
            .zip(&self.atom_elements)
            .filter_map(|(&(entity, _), &element)| Some((element, widths.get(&entity).copied()?)))
            .collect();
        let mut widths_before = Vec::with_capacity(atoms.len() + 1);
        widths_before.push(Px(0.0));
        for &(_, width) in &atoms {
            widths_before.push(*widths_before.last().unwrap() + width);
        }
        // the width of the boxes in front of the element, and of the element itself if `including`
        let width_of_atoms = |element: u32, including: bool| {
            let before = atoms.partition_point(|&(atom, _)| if including { atom <= element } else { atom < element });
            widths_before[before]
        };
        for (index, bp) in break_points.of_mut(self.break_points).iter_mut().enumerate() {
            if index == 0 {
                continue;
            }
            // a break in front of a box does not include the box
            let shift = width_of_atoms(bp.element, bp.char_index() > ATOM_BREAK_BEFORE);
            bp.advance_before += shift;
            bp.advance_after += shift;
        }
        for tie in &mut self.ties {
            tie.advance += width_of_atoms(tie.element, false);
        }
        for leader in &mut self.leaders {
            leader.advance += width_of_atoms(leader.element, false);
        }
        for tab in &mut self.tabs {
            tab.advance += width_of_atoms(tab.element, false);
        }
        // The runs are shifted by the boxes in front of them; the run of a box itself gets its
        // width.
        for run in &mut self.bidi_runs {
            let element = run.element as u32;
            run.advance_start += width_of_atoms(element, false);
            run.advance_end += width_of_atoms(element, true);
        }
        let mut shift = Px(0.0);
        for (entity, offset) in &mut self.atom_offsets {
            *offset += shift;
            shift += widths.get(entity).copied().unwrap_or_default();
        }
    }
}

impl Component for InlineFormattingContext {
    type Storage = DenseVecStorage<Self>;
}

/// Finds the break points of the paragraphs of a world: of all of them, or of the ones in `only`
/// (sorted), which get new break points behind those of the others (their text changed: see
/// `super::patch_references`).
#[derive(Default)]
pub struct FindPossibleLineBreaks {
    pub only: Option<Vec<Entity>>,
}

/// The `char_index` of the break point in front of an inline-level box.
const ATOM_BREAK_BEFORE: usize = 0;
/// The `char_index` of the break point behind an inline-level box.
const ATOM_BREAK_AFTER: usize = 1;

/// Whether a break point is one that `overflow-wrap` adds inside of a word, and which one.
/// A line only breaks there if the word does not fit on a line (see `BreakOpportunity`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum EmergencyBreak {
    #[default]
    No,
    /// `overflow-wrap: break-word`: not a break for the min-content width.
    BreakWord,
    /// `overflow-wrap: anywhere`: a break for the min-content width too.
    Anywhere,
}

#[derive(Debug, Copy, Clone)]
pub struct BreakPoint {
    /// The index of the element of the break point in `InlineFormattingContext::elements`.
    pub element: u32,
    pub char_index: u32,
    pub advance_before: Px,
    pub advance_after: Px,
    pub flags: BreakFlags,
    /// The width of what is only at the end of a line that ends here: the hyphen, or the
    /// spaces that hang there (see [`BreakPoint::hyphen_width`] and [`BreakPoint::end_space`]).
    pub end_width: Px,
    pub glue_stretch: Px,
    pub glue_shrink: Px,
    pub penalty: i16,
}

/// The yes-or-no properties of a [`BreakPoint`], in one byte.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub struct BreakFlags(u8);

impl BreakFlags {
    const FORCED: u8 = 1;
    const SPACE: u8 = 2;
    /// A break between two letters (without a space) where a justified line is stretched, like
    /// between Chinese characters. The extra space goes in front of the character at
    /// `char_index`.
    const INTER_LETTER: u8 = 4;
    const HYPHEN: u8 = 8;
    /// Bits 4 and 5: the [`EmergencyBreak`].
    const EMERGENCY_SHIFT: u8 = 4;
    /// The space in front of this break point collapses away when a line starts here (it is not
    /// preserved by `white-space`): the line begins behind the space (CSS Text 3, phase 2).
    const COLLAPSIBLE_SPACE: u8 = 64;
    /// A break in a formula, which is a last resort: a box is not made narrower for it.
    const IN_FORMULA: u8 = 128;

    /// The flags, with the space in front treated as collapsible at the start of a line.
    pub const fn collapsible(self) -> Self {
        BreakFlags(self.0 | Self::COLLAPSIBLE_SPACE)
    }

    /// The flags, with the space in front kept at the start of a line.
    const fn not_collapsible(self) -> Self {
        BreakFlags(self.0 & !Self::COLLAPSIBLE_SPACE)
    }

    /// The flags, for a break that does not count for the min-content width.
    const fn in_formula(self) -> Self {
        BreakFlags(self.0 | Self::IN_FORMULA)
    }

    pub const fn new(forced: bool, emergency: EmergencyBreak, space: bool, inter_letter: bool, hyphen: bool) -> Self {
        BreakFlags(
            (forced as u8 * Self::FORCED)
                | (space as u8 * Self::SPACE)
                | (inter_letter as u8 * Self::INTER_LETTER)
                | (hyphen as u8 * Self::HYPHEN)
                | ((emergency as u8) << Self::EMERGENCY_SHIFT),
        )
    }
}

/// A byte offset in a text, as a break point stores it (4 GiB of text in one paragraph is far
/// beyond what the layout can handle anyway).
fn offset(index: usize) -> u32 {
    u32::try_from(index).expect("a paragraph with more than 4 GiB of text")
}

impl BreakPoint {
    /// The byte offset in the text of the element (see the constants for atoms).
    pub fn char_index(&self) -> usize {
        self.char_index as usize
    }
    pub fn forced(&self) -> bool {
        self.flags.0 & BreakFlags::FORCED != 0
    }
    pub fn space(&self) -> bool {
        self.flags.0 & BreakFlags::SPACE != 0
    }
    /// Whether the space that this break point is behind collapses away at the start of a line.
    pub fn collapsible_space(&self) -> bool {
        self.flags.0 & BreakFlags::COLLAPSIBLE_SPACE != 0
    }
    pub fn inter_letter(&self) -> bool {
        self.flags.0 & BreakFlags::INTER_LETTER != 0
    }
    /// The width of the hyphen that a line that ends here gets.
    pub fn hyphen_width(&self) -> Px {
        if self.hyphen() { self.end_width } else { Px(0.0) }
    }
    /// The width of the spaces in front of the break that stay and hang at the end of the line
    /// (CSS Text 3, 4.1.2). At a soft break (one that is a [`space`](Self::space)) they are not
    /// a part of the line. In front of a forced break and at the end of the paragraph, preserved
    /// spaces are, and only those that do not fit hang: `advance_before` is behind them then.
    pub fn end_space(&self) -> Px {
        if self.hyphen() { Px(0.0) } else { self.end_width }
    }
    /// The part of [`end_space`](Self::end_space) that is in front of `advance_before`.
    fn end_space_inside(&self) -> Px {
        if self.space() { Px(0.0) } else { self.end_space() }
    }
    /// Where the content of a line that ends here ends, without the spaces behind it.
    fn content_end(&self) -> Px {
        self.advance_before - self.end_space_inside()
    }
    /// The part of [`end_space`](Self::end_space) that is behind `advance_before`.
    fn end_space_outside(&self) -> Px {
        if self.space() { self.end_space() } else { Px(0.0) }
    }
    pub fn hyphen(&self) -> bool {
        self.flags.0 & BreakFlags::HYPHEN != 0
    }
    /// Makes this forced break (or the end of the paragraph) the one behind the spaces that the
    /// soft break `spaces` was behind, whose `white-space` is `white_space`. Preserved spaces
    /// stay a part of the line.
    fn end_with_spaces(&mut self, spaces: &BreakPoint, white_space: WhiteSpace) {
        self.end_width = spaces.end_width;
        if !white_space.preserves_spaces() {
            self.advance_before = spaces.advance_before;
            self.flags.0 |= BreakFlags::SPACE;
        }
    }
    /// Whether the content in front of the break is a piece of its own for the min-content width.
    fn ends_piece(&self) -> bool {
        self.emergency() != EmergencyBreak::BreakWord && self.flags.0 & BreakFlags::IN_FORMULA == 0
    }
    pub fn emergency(&self) -> EmergencyBreak {
        // (only bits 4 and 5: the ones above are flags of their own)
        match (self.flags.0 & 0b0011_0000) >> BreakFlags::EMERGENCY_SHIFT {
            0 => EmergencyBreak::No,
            1 => EmergencyBreak::BreakWord,
            _ => EmergencyBreak::Anywhere,
        }
    }
}

/// Where the break points of a paragraph are in the [`BreakPointStore`]. The default is none.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BreakRange {
    start: u32,
    end: u32,
}

/// The break points of all the paragraphs of a world, which `FindPossibleLineBreaks` finds, in
/// one buffer: a paragraph has a [`BreakRange`] of it. The room of the buffer is reserved for the
/// text of the world before the break points are found (see [`with_room_for`](Self::with_room_for)).
/// Unlike glyphs, break points cannot be found again where they are needed: if a text has more
/// of them than the room was made for, the buffer grows.
#[derive(Debug, Default)]
pub struct BreakPointStore {
    points: Vec<BreakPoint>,
    /// The buffer of the sorting of the break points of a paragraph (see `sort_break_points`).
    sorting: Vec<BreakPoint>,
}

impl BreakPointStore {
    /// A store with room for the break points of `texts` in paragraphs with `elements` elements
    /// in all. A text breaks at its spaces and hyphenation points, and between the letters of
    /// CJK text (three bytes each in UTF-8): the documents of the gallery have a break point for
    /// every fourth to tenth byte, and one for every third byte is more than there are but in
    /// text with a lot of short words. An element can add a break point in front of it, one
    /// behind it and a forced one, and a paragraph has one at its start and one at its end.
    pub fn with_room_for<'t>(texts: impl IntoIterator<Item = &'t str>, elements: usize, paragraphs: usize) -> Self {
        let bytes: usize = texts.into_iter().map(str::len).sum();
        BreakPointStore {
            points: Vec::with_capacity(bytes / 3 + 3 * elements + 2 * paragraphs),
            sorting: Vec::new(),
        }
    }

    /// The break points of a paragraph: none once the store is freed (see `LineBoxCreator`).
    pub fn of(&self, range: BreakRange) -> &[BreakPoint] {
        self.points.get(range.start as usize..range.end as usize).unwrap_or(&[])
    }

    pub fn of_mut(&mut self, range: BreakRange) -> &mut [BreakPoint] {
        &mut self.points[range.start as usize..range.end as usize]
    }
}

/// Sorts the break points of a paragraph by their place, keeping the order of the ones at the
/// same place: a merge sort through `buffer`, which keeps its room for the next paragraph (the
/// stable sort of the standard library allocates its buffer every time).
fn sort_break_points(points: &mut [BreakPoint], buffer: &mut Vec<BreakPoint>) {
    let key = |point: &BreakPoint| (point.element, point.char_index());
    if points.is_sorted_by_key(key) {
        return;
    }
    buffer.clear();
    buffer.extend_from_slice(points);
    let count = points.len();
    // whether the runs that are sorted are in `buffer` (or in `points`)
    let mut in_buffer = true;
    let mut width = 1;
    while width < count {
        let (from, to): (&[BreakPoint], &mut [BreakPoint]) =
            if in_buffer { (buffer, &mut *points) } else { (&*points, buffer) };
        for start in (0..count).step_by(2 * width) {
            let (middle, end) = ((start + width).min(count), (start + 2 * width).min(count));
            let (mut left, mut right) = (start, middle);
            for place in &mut to[start..end] {
                // (the left one first if they are at the same place)
                if left < middle && (right == end || key(&from[left]) <= key(&from[right])) {
                    *place = from[left];
                    left += 1;
                } else {
                    *place = from[right];
                    right += 1;
                }
            }
        }
        in_buffer = !in_buffer;
        width *= 2;
    }
    if in_buffer {
        points.copy_from_slice(buffer);
    }
}

/// A no-break space (see `is_no_break_space`): a gap between words that justification stretches
/// and shrinks like a space (CSS Text 3 counts U+00A0 among the word separators), where the line
/// cannot break, like a tie (`~`) of TeX.
#[derive(Debug, Copy, Clone)]
pub struct Tie {
    /// The index of the element of the space in `InlineFormattingContext::elements`.
    pub element: u32,
    /// The advance (like those of the break points) in front of the space.
    pub advance: Px,
    pub stretch: Px,
    pub shrink: Px,
}

/// A tab in text that preserves spaces.
#[derive(Debug, Copy, Clone)]
pub struct Tab {
    /// The index of its element in `InlineFormattingContext::elements`.
    pub element: u32,
    /// Where it is in the text of the element.
    pub char_index: usize,
    /// Its advance, without the widths of the tabs in front of it.
    pub advance: Px,
    pub stops: components::TabStops,
    /// Whether it hangs at the end of a line (`pre-wrap`).
    pub hangs: bool,
    /// Whether it is like a letter: a line does not break behind it (`pre`).
    pub letter: bool,
}

/// Whether a tab that is like a letter is between two break points. (It has no width in their
/// advances, so these do not tell.)
fn tab_between(tabs: &[Tab], from: &BreakPoint, to: &BreakPoint) -> bool {
    let index_of = |point: &BreakPoint| {
        let place = (point.element, point.char_index());
        tabs.partition_point(|tab| (tab.element, tab.char_index) < place)
    };
    !tabs.is_empty() && tabs[index_of(from)..index_of(to).max(index_of(from))].iter().any(|tab| tab.letter)
}

/// The placeholder of a `leader()`: where it is, by advance.
#[derive(Debug, Copy, Clone)]
pub struct LeaderAt {
    /// The index of the element of the leader in `InlineFormattingContext::elements`.
    pub element: u32,
    pub advance: Px,
}

// TODO: test this
impl<'a> System<'a> for FindPossibleLineBreaks {
    type SystemData = (
        Entities<'a>,
        WriteStorage<'a, InlineFormattingContext>,
        WriteStorage<'a, components::TextRun>,
        ReadStorage<'a, components::IntrinsicSize>,
        ReadStorage<'a, ComputedValues>,
        Read<'a, FontMap>,
        Write<'a, super::text::GlyphStore>,
        Write<'a, BreakPointStore>,
        ReadStorage<'a, components::BreakableMath>,
    );

    fn run(
        &mut self,
        (entities, mut inline_formatting_contexts, mut text_runs, intrinsic_sizes, computed_values, font_map, mut glyph_store, mut store, breakable_math): Self::SystemData,
    ) {
        let mut dictionaries = HyphenationDictionaries::default();
        // the glyphs of the text run that is measured, reused for the next one: what is kept of
        // them is a compact copy in the store, which has room for all the text there is
        let mut shaped = Vec::new();
        // the operators of the characters that may hang, which are shaped to be measured
        let mut measuring = TextOps::default();
        // the hyphenation points of the text run (byte offsets), and the width in front of each of
        // its glyphs, reused for the next one
        let mut hyphenation: Vec<usize> = Vec::new();
        let mut prefix_widths: Vec<(usize, i64)> = Vec::new();
        // (the paragraphs of `only` are added to the stores, which keep the others)
        if self.only.is_none() {
            *glyph_store = super::text::GlyphStore::with_room_for(
                (&text_runs).join().map(|run| (run.text.as_str(), run.face.fallback.letter_spacing != 0.0)),
            );
            *store = BreakPointStore::with_room_for(
                (&text_runs).join().map(|run| run.text.as_str()),
                (&inline_formatting_contexts).join().map(|context| context.elements.len()).sum(),
                (&inline_formatting_contexts).join().count(),
            );
        }

        for (entity, InlineFormattingContext {
            elements,
            break_points: range,
            ties,
            leaders,
            tabs,
            formulas,
            hanging,
            spacing_trim,
            hangs,
            edge_spacings,
            autospaces,
            flow,
            atom_offsets,
            atom_elements,
            direction,
            plaintext,
            bidi_override,
            base_rtl,
            later_paragraphs,
            bidi_runs,
            edge_places,
            breaking,
            behind_last_break,
            ..
        }) in (&entities, &mut inline_formatting_contexts).join()
        {
            if self.only.as_ref().is_some_and(|only| only.binary_search(&entity).is_err()) {
                continue;
            }
            *breaking = std::sync::OnceLock::new();
            ties.clear();
            leaders.clear();
            tabs.clear();
            formulas.clear();
            hangs.clear();
            edge_spacings.clear();
            autospaces.clear();
            *range = BreakRange::default();
            *behind_last_break = None;
            // an empty block (e.g. `<div></div>`) has an inline formatting context without content
            if elements.is_empty() {
                continue;
            }
            // the break points of the paragraph are added at the end of the store
            let BreakPointStore { points: break_points, sorting } = &mut *store;
            let first = break_points.len();

            let levels = super::bidi::resolve_levels(
                elements,
                &text_runs,
                super::bidi::BaseDirection {
                    rtl: *direction == Direction::Rtl,
                    plaintext: *plaintext,
                    bidi_override: *bidi_override,
                },
                |entity| computed_values.get(entity).is_some_and(|style| style.box_.line_break == LineBreak::Force),
            );
            *base_rtl = levels.base_rtl;
            *later_paragraphs = levels.later_paragraphs;
            let element_runs = levels.element_runs;
            *edge_places =
                if element_runs.is_some() { super::bidi::edge_places(elements, &text_runs) } else { vec![] };
            // the runs of an element, or none if the paragraph is left-to-right
            let runs_of = |index: usize| -> &[(usize, usize, u8)] {
                element_runs.as_ref().map_or(&[], |runs| &runs[index])
            };

            *autospaces = autospace::in_paragraph(elements, &text_runs, runs_of, |entity| {
                computed_values.get(entity).is_some_and(|style| style.box_.line_break == LineBreak::Force)
            });
            // where they are in the advances
            let mut autospace_ends: Vec<(Px, Px)> = Vec::new();

            // insert first breakpoint at beginning
            break_points.push(BreakPoint {
                element: 0,
                char_index: 0,
                advance_before: Px(0.0),
                advance_after: Px(0.0),
                flags: BreakFlags::new(false, EmergencyBreak::No, false, false, false),
                end_width: Px(0.0),
                glue_stretch: Px(0.0),
                glue_shrink: Px(0.0),
                penalty: 0,
            });

            // whether an element has content (text, or an inline-level box) behind it
            let mut content_after = vec![false; elements.len()];
            for index in (0..elements.len().saturating_sub(1)).rev() {
                let later = elements[index + 1];
                content_after[index] = content_after[index + 1]
                    || text_runs.get(later).is_some_and(|run| !run.text.trim_matches(is_breakable_space).is_empty())
                    || intrinsic_sizes.get(later).is_some()
                    || computed_values
                        .get(later)
                        .is_some_and(|style| style.box_.display.is_atomic_inline());
            }

            // The next element that has text (not only spaces) behind each element. A soft wrap
            // opportunity between two pieces of text belongs to their common ancestor, so behind
            // a space at the end of `nowrap` text there is one unless the text after it is in the
            // same `nowrap` element:
            // `<span style="white-space: nowrap">a </span> <span style="white-space: nowrap">b</span>`.
            let mut next_text: Vec<Option<usize>> = vec![None; elements.len()];
            for index in (0..elements.len().saturating_sub(1)).rev() {
                next_text[index] = match text_runs.get(elements[index + 1]) {
                    Some(run) if !run.text.trim_matches(is_breakable_space).is_empty() => Some(index + 1),
                    Some(_) => next_text[index + 1],
                    None => None,
                };
            }
            // whether a line may break between an element and the next text, behind a space of
            // the first: not if both are in the same region of `nowrap` text
            let wraps_before_next: Vec<bool> = (0..elements.len())
                .map(|index| {
                    next_text[index].is_some_and(|later| {
                        let region = |entity: Entity| text_runs.get(entity).and_then(|run| run.nowrap_region);
                        region(elements[index]).is_none() || region(elements[index]) != region(elements[later])
                    })
                })
                .collect();

            // whether a forced break follows an element, with nothing but empty text in between
            let mut breaks_behind = vec![false; elements.len()];
            for index in (0..elements.len().saturating_sub(1)).rev() {
                let later = elements[index + 1];
                breaks_behind[index] = computed_values.get(later).is_some_and(|style| style.box_.line_break == LineBreak::Force)
                    || breaks_behind[index + 1] && text_runs.get(later).is_some_and(|run| run.text.is_empty());
            }

            // the last character of the text run in front of each element, for the break that
            // `overflow-wrap` adds between two runs (none if an inline box is in between)
            let last_before: Vec<Option<char>> = (0..elements.len())
                .map(|index| {
                    index
                        .checked_sub(1)
                        .and_then(|before| text_runs.get(elements[before]))
                        .and_then(|run| run.text.chars().next_back())
                })
                .collect();
            let break_rules_of = |entity: Entity| BreakRules::of(computed_values.get(entity));
            let break_contexts: Vec<BreakContext> = (0..elements.len())
                .map(|index| {
                    let text_of = |index: usize| elements.get(index).and_then(|&entity| text_runs.get(entity)).map(|run| &run.text);
                    let mut before = index.checked_sub(1).and_then(text_of).into_iter().flat_map(|text| text.chars().rev());
                    let last = before.next();
                    BreakContext {
                        before: [before.next(), last],
                        after: text_of(index + 1).and_then(|text| text.chars().next()),
                        boundary: last.map(|_| break_rules_of(elements[index - 1]).between(break_rules_of(elements[index]))),
                    }
                })
                .collect();
            let breaks_anywhere =
                |entity: Entity| computed_values.get(entity).is_some_and(|style| style.text.line_break == LineBreakRules::Anywhere);
            // the character in front of an element and the one behind it, with only empty text and
            // bidi controls in between: none if a box is next to it
            let is_empty_text = |run: &components::TextRun| !text_beside(run) && run.leader.is_none();
            let char_before = |text_runs: &WriteStorage<components::TextRun>, index: usize| -> Option<(char, Entity)> {
                let before = elements[..index].iter().rev().map(|&entity| (text_runs.get(entity), entity));
                let (run, entity) = before.into_iter().find(|(run, _)| !run.is_some_and(is_empty_text))?;
                Some((run?.text.chars().next_back()?, entity))
            };
            let char_behind = |text_runs: &WriteStorage<components::TextRun>, index: usize| -> Option<(char, Entity)> {
                let behind = elements[index + 1..].iter().map(|&entity| (text_runs.get(entity), entity));
                let (run, entity) = behind.into_iter().find(|(run, _)| !run.is_some_and(is_empty_text))?;
                Some((run?.text.chars().next()?, entity))
            };
            // The breaks of a text with `line-break: anywhere`, also those between two such texts: a
            // line breaks in front of the start of an inline box and behind its end, not between
            // them and its text.
            let anywhere_of = |text_runs: &WriteStorage<components::TextRun>, index: usize| -> Option<Anywhere> {
                let entity = elements[index];
                if !breaks_anywhere(entity) {
                    return None;
                }
                let break_spaces = computed_values.get(entity).is_some_and(|style| style.text.white_space == WhiteSpace::BreakSpaces);
                let starts_box = |entity: Entity| text_runs.get(entity).and_then(|run| run.inline_edge).map(|edge| edge.start);
                let behind_start = elements[..index]
                    .iter()
                    .rev()
                    .take_while(|&&entity| text_runs.get(entity).is_some_and(is_empty_text))
                    .any(|&entity| starts_box(entity) == Some(true));
                let after = match text_runs.get(entity) {
                    Some(run) if text_beside(run) => run.text.chars().next(),
                    _ if starts_box(entity) == Some(true) => char_behind(text_runs, index).map(|(ch, _)| ch),
                    _ => None,
                };
                let before = char_before(text_runs, index).filter(|&(_, entity)| breaks_anywhere(entity));
                let at_start = !behind_start
                    && before.zip(after).is_some_and(|((before, _), after)| {
                        let pair: String = [before, after].into_iter().collect();
                        breaks_anywhere_between(before, after, break_spaces) && pair.grapheme_indices(true).nth(1).is_some()
                    });
                Some(Anywhere { break_spaces, at_start })
            };
            let glues = |(ch, entity): (char, Entity)| glues_to_boxes(ch) && !breaks_anywhere(entity);
            // the break points that `overflow-wrap` adds inside of the words of a text run
            let mut emergency_points: Vec<BreakPoint> = Vec::new();
            let mut advance = Pen::default();
            // the runs that are shaped together with the ones next to them
            let plain: Vec<bool> = elements
                .iter()
                .map(|&entity| {
                    text_runs.get(entity).is_some_and(|run| run.leader.is_none())
                        && computed_values.get(entity).is_none_or(|style| {
                            !style.text.white_space.preserves_newlines() && style.box_.line_break != LineBreak::Force
                        })
                })
                .collect();
            let together = shape_across_elements(elements, &text_runs, &plain, runs_of, &font_map);

            for (index, &entity) in elements.iter().enumerate() {
                let element = index as u32;
                let element_start = advance;
                if text_runs.get(entity).is_some_and(|run| run.leader.is_some()) {
                    leaders.push(LeaderAt { element, advance: advance.px() });
                }
                // whether a soft hyphen at the start of the text is behind a word
                let hyphen_at_start = text_runs.get(entity).is_some_and(|run| run.manual_hyphen_points.first() == Some(&0))
                    && char_before(&text_runs, index).is_some_and(|(ch, _)| !ch.is_whitespace());
                let anywhere = anywhere_of(&text_runs, index);
                if let Some(text_run) = text_runs.get_mut(entity) {
                    let font = &font_map[&text_run.face.font_name];
                    let levels = runs_of(index);
                    let own_autospaces = autospaces_of(autospaces, index);
                    // the glyphs of the run as `(cluster, width)`, for the advances of the bidi
                    // runs
                    let mut glyph_widths: Vec<(usize, Fixed)> = Vec::new();
                    let white_space = computed_values.get(entity).map(|style| style.text.white_space).unwrap_or_default();
                    if white_space.preserves_newlines() {
                        // The text is set in segments between its new lines, which are line
                        // breaks. Where the lines wrap (`pre-wrap` and `pre-line`) they break
                        // after the spaces. Not here: hyphenation.
                        let wraps = white_space.wraps();
                        let break_spaces = white_space == WhiteSpace::BreakSpaces;
                        // the glyphs of all segments, with their clusters in the whole text
                        shaped.clear();
                        // the sum of the advances of the glyphs so far (see `Pen::plus_fixed`)
                        let run_start_advance = advance;
                        let font_size = text_run.face.font_size;
                        let mut fixed: i64 = 0;
                        let emergency = emergency_kind(computed_values.get(entity), wraps);
                        let mut last_emergency = usize::MAX;
                        let mut other_breaks = if wraps {
                            break_opportunities_between_letters(&text_run.text, break_rules_of(entity), break_contexts[index], anywhere)
                        } else {
                            break_opportunities_between_letters("", WordBreak::Normal.into(), BreakContext::default(), None)
                        };
                        let mut segments = Vec::new();
                        let mut segment_start = 0;
                        for (newline_index, _) in text_run.text.match_indices('\n') {
                            segments.push((segment_start, newline_index));
                            segment_start = newline_index + 1;
                        }
                        segments.push((segment_start, text_run.text.len()));
                        for (number, &(segment_start, segment_end)) in segments.iter().enumerate() {
                            let last = number + 1 == segments.len();
                            // the spaces that the glyphs are in: where they start, and how
                            // much the first one stretches and shrinks (the others are ties)
                            let mut spaces: Option<(Px, Px, Px)> = None;
                            // where the last space ends that is not removed at the end of a line
                            let mut kept_end = Px(0.0);
                            let mut push_spaces = |spaces: (Px, Px, Px), kept_end: Px, end: usize, advance: Pen| {
                                break_points.push(BreakPoint {
                                    element,
                                    char_index: offset(end),
                                    advance_before: spaces.0,
                                    advance_after: advance.px(),
                                    flags: BreakFlags::new(false, EmergencyBreak::No, true, false, false),
                                    end_width: (kept_end - spaces.0).max(Px(0.0)),
                                    glue_stretch: spaces.1,
                                    glue_shrink: spaces.2,
                                    penalty: 0,
                                });
                            };
                            let first_glyph = shaped.len();
                            shape_with_levels_into(
                                &text_run.text[segment_start..segment_end],
                                segment_start,
                                levels,
                                font,
                                &text_run.face.fallback,
                                &mut shaped,
                            );
                            add_autospaces(&mut shaped[first_glyph..], own_autospaces, segment_start..segment_end, 1);
                            for glyph in first_glyph..shaped.len() {
                                shaped[glyph].1.cluster += segment_start as u32;
                                let (position, info) = shaped[glyph];
                                let cluster = info.cluster as usize;
                                let advance = run_start_advance.plus_fixed(fixed, font_size);
                                let is_space = wraps && text_run.text[cluster..].starts_with(is_breakable_space);
                                let is_tab = text_run.text.as_bytes()[cluster] == b'\t';
                                if is_tab && let Some(stops) = text_run.tab_stops {
                                    let hangs = white_space == WhiteSpace::PreWrap;
                                    tabs.push(Tab { element, char_index: cluster, advance: advance.px(), stops, hangs, letter: !wraps });
                                }
                                let letter_break = other_breaks.peek() == Some(&cluster);
                                if !letter_break {
                                    emergency_points.extend(emergency_break_point(
                                        emergency,
                                        element,
                                        &text_run.text,
                                        cluster,
                                        advance.px(),
                                        levels,
                                        &mut last_emergency,
                                        last_before[index],
                                        break_spaces,
                                    ));
                                } else if wraps {
                                    // (with the emergency breaks: `push_spaces` borrows `break_points`)
                                    emergency_points.push(letter_break_point(
                                        element,
                                        &text_run.text,
                                        cluster,
                                        advance.px(),
                                        levels,
                                        font_size,
                                    ));
                                }
                                // (a break inside a cluster is not possible)
                                while other_breaks.peek().is_some_and(|&index| index <= cluster) {
                                    other_breaks.next();
                                }
                                if !is_space && let Some(run) = spaces.take() {
                                    push_spaces(run, kept_end, cluster, advance);
                                }
                                let stretch = font_size.scale_ratio(position.x_advance.0, Fixed::PER_EM * 2);
                                let shrink = font_size.scale_ratio(position.x_advance.0, Fixed::PER_EM * 3);
                                if is_space && !break_spaces && spaces.is_none() {
                                    spaces = Some((advance.px(), stretch, shrink));
                                } else if is_space && !is_tab || wraps && text_run.text[cluster..].starts_with(is_no_break_space) {
                                    ties.push(Tie { element, advance: advance.px(), stretch, shrink });
                                }
                                let behind = run_start_advance.plus_fixed(fixed + i64::from(position.x_advance.0), font_size);
                                if is_space && (white_space.preserves_spaces() || !text_run.text[cluster..].starts_with(is_removed_at_line_end)) {
                                    kept_end = behind.px();
                                }
                                if is_space && break_spaces {
                                    // a break behind the space, which is a part of the line
                                    let end = cluster + text_run.text[cluster..].chars().next().map_or(0, char::len_utf8);
                                    emergency_points.push(BreakPoint {
                                        element,
                                        char_index: offset(end),
                                        advance_before: behind.px(),
                                        advance_after: behind.px(),
                                        flags: BreakFlags::default(),
                                        end_width: Px(0.0),
                                        glue_stretch: Px(0.0),
                                        glue_shrink: Px(0.0),
                                        penalty: 0,
                                    });
                                }
                                glyph_widths.push((cluster, position.x_advance));
                                fixed += i64::from(position.x_advance.0);
                            }
                            let advance = run_start_advance.plus_fixed(fixed, font_size);
                            // (the ones in front of a new line are joined with its break below)
                            if let Some(run) = spaces.take() {
                                push_spaces(run, kept_end, segment_end, advance);
                            }
                            if !last {
                                break_points.push(BreakPoint {
                                    element,
                                    char_index: offset(segment_end + 1),
                                    advance_before: advance.px(),
                                    advance_after: advance.px(),
                                    flags: BreakFlags::new(true, EmergencyBreak::No, false, false, false),
                                    end_width: Px(0.0),
                                    glue_stretch: Px(0.0),
                                    glue_shrink: Px(0.0),
                                    penalty: -10_000,
                                });
                            }
                        }
                        break_points.append(&mut emergency_points);
                        advance = run_start_advance.plus_fixed(fixed, font_size);
                        push_bidi_runs(bidi_runs, index, levels, &glyph_widths, element_start, font_size);
                        push_autospace_ends(&mut autospace_ends, &shaped, own_autospaces, run_start_advance, font_size);
                        remove_autospaces(&mut shaped, own_autospaces);
                        text_run.glyphs = glyph_store.push(&shaped);
                        // (a `<br>` has a text run of its own, with no text: it ends the line)
                        if computed_values.get(entity).is_some_and(|style| style.box_.line_break == LineBreak::Force) {
                            break_points.push(forced_break_point(element, advance.px()));
                        }
                        continue;
                    }
                    shaped.clear();
                    let grouped = together.get(&index);
                    text_run.face.fallback.neighbours = grouped.and_then(|run| run.neighbours.clone());
                    match grouped {
                        Some(run) => shaped.extend_from_slice(&run.glyphs),
                        None => shape_with_levels_into(&text_run.text, 0, levels, font, &text_run.face.fallback, &mut shaped),
                    }
                    add_autospaces(&mut shaped, own_autospaces, 0..text_run.text.len(), 1);
                    if !levels.is_empty() {
                        glyph_widths = shaped.iter().map(|(position, info)| (info.cluster as usize, position.x_advance)).collect();
                    }
                    // the advances of the glyphs are summed up exactly (see `Pen::plus_fixed`)
                    let run_start_advance = advance;
                    let font_size = text_run.face.font_size;
                    let pen_at = |fixed: i64| run_start_advance.plus_fixed(fixed, font_size);
                    let mut fixed: i64 = 0;
                    // `white-space: nowrap` text has no soft wrap opportunities at all, except
                    // behind a space at its end, which keeps the space from adding to the width
                    // of a line that ends there.
                    let wraps = computed_values
                        .get(entity)
                        .is_none_or(|style| style.text.white_space.wraps());
                    let mut other_breaks = if wraps {
                        break_opportunities_between_letters(&text_run.text, break_rules_of(entity), break_contexts[index], anywhere)
                    } else {
                        break_opportunities_between_letters("", WordBreak::Normal.into(), BreakContext::default(), None)
                    };
                    let emergency = emergency_kind(computed_values.get(entity), wraps);
                    let mut last_emergency = usize::MAX;
                    for (pos, glyph_info) in shaped.iter() {
                        let cluster = glyph_info.cluster as usize;
                        let advance = pen_at(fixed);
                        if other_breaks.peek() != Some(&cluster) {
                            emergency_points.extend(emergency_break_point(
                                emergency,
                                element,
                                &text_run.text,
                                cluster,
                                advance.px(),
                                levels,
                                &mut last_emergency,
                                last_before[index],
                                false,
                            ));
                        }
                        if other_breaks.peek() == Some(&cluster) {
                            other_breaks.next();
                            // (the glyph still advances the pen when there is no break here)
                            if wraps {
                                break_points.push(letter_break_point(
                                    element,
                                    &text_run.text,
                                    cluster,
                                    advance.px(),
                                    levels,
                                    font_size,
                                ));
                            }
                        }
                        // a break inside a cluster (e.g. a ligature) is not possible
                        while other_breaks.peek().is_some_and(|&index| index <= cluster) {
                            other_breaks.next();
                        }
                        let cur_char = &text_run.text[glyph_info.cluster as usize..];
                        // Only a space at the very end of the paragraph, or in front of text that
                        // wraps, is a break in `nowrap` text: one in front of more content (an
                        // inline-level box, more `nowrap` text) is not.
                        let ends_run = cur_char.trim_start_matches(is_breakable_space).is_empty()
                            && (!content_after[index] || wraps_before_next[index] || breaks_behind[index]);
                        if cur_char.starts_with(is_breakable_space) && (wraps || ends_run) {
                            let advance_before = advance;
                            fixed += i64::from(pos.x_advance.0);
                            let advance_after = pen_at(fixed);

                            let ws_len = cur_char.len() - cur_char.trim_start_matches(is_breakable_space).len();
                            let char_index = offset(cluster + ws_len);
                            let stretch = font_size.scale_ratio(pos.x_advance.0, Fixed::PER_EM * 2);
                            let shrink = font_size.scale_ratio(pos.x_advance.0, Fixed::PER_EM * 3);
                            let removed = cur_char.starts_with(is_removed_at_line_end);
                            // the spaces that follow each other (like two U+3000) have one break
                            let previous = break_points[first..].last_mut().filter(|last| {
                                last.space() && last.element == element && last.char_index == char_index
                            });
                            if let Some(previous) = previous {
                                previous.advance_after = advance_after.px();
                                if !removed {
                                    previous.flags = previous.flags.not_collapsible();
                                    previous.end_width = advance_after.px() - previous.advance_before;
                                }
                                ties.push(Tie { element, advance: advance.px(), stretch, shrink });
                            } else {
                                let flags = BreakFlags::new(false, EmergencyBreak::No, true, false, false);
                                break_points.push(BreakPoint {
                                    element,
                                    char_index,
                                    advance_before: advance_before.px(),
                                    advance_after: advance_after.px(),
                                    flags: if removed { flags.collapsible() } else { flags },
                                    end_width: if removed { Px(0.0) } else { advance_after.px() - advance_before.px() },
                                    glue_stretch: stretch,
                                    glue_shrink: shrink,
                                    penalty: 0,
                                });
                            }
                        } else {
                            if wraps && cur_char.starts_with(is_no_break_space) {
                                let glyph_advance = pos.x_advance.0;
                                ties.push(Tie {
                                    element,
                                    advance: advance.px(),
                                    stretch: font_size.scale_ratio(glyph_advance, Fixed::PER_EM * 2),
                                    shrink: font_size.scale_ratio(glyph_advance, Fixed::PER_EM * 3),
                                });
                            }
                            fixed += i64::from(pos.x_advance.0);
                        }
                    }
                    advance = pen_at(fixed);
                    hyphenation.clear();
                    match text_run.hyphens {
                        _ if !wraps || breaks_anywhere(entity) => {}
                        crate::style::properties::specified::Hyphens::None => {}
                        crate::style::properties::specified::Hyphens::Manual => {
                            hyphenation.extend_from_slice(&text_run.manual_hyphen_points);
                        }
                        crate::style::properties::specified::Hyphens::Auto
                            if !text_run.manual_hyphen_points.is_empty() =>
                        {
                            hyphenation.extend_from_slice(&text_run.manual_hyphen_points);
                        }
                        crate::style::properties::specified::Hyphens::Auto => {
                            // without a dictionary for the language, words are not hyphenated
                            if dictionaries.get(&text_run.lang).is_some() {
                                for (word_start, word_end) in word_ranges(&text_run.text) {
                                    let word = &text_run.text[word_start..word_end];
                                    hyphenation.extend(
                                        dictionaries
                                            .points(&text_run.lang, word, text_run.hyphenate_limits)
                                            .iter()
                                            .map(|offset| word_start + offset),
                                    );
                                }
                            }
                        }
                    }
                    if !hyphenation.is_empty() {
                        // The width of the text in front of a glyph, from the shaping of the
                        // whole run above: `(cluster, width of all glyphs before it)`.
                        prefix_widths.clear();
                        let mut width: i64 = 0;
                        for (position, glyph_info) in shaped.iter() {
                            prefix_widths.push((glyph_info.cluster as usize, width));
                            width += i64::from(position.x_advance.0);
                        }
                        let run_width = width;
                        // Clusters are monotone, so the width in front of a cluster boundary is
                        // found by a binary search.
                        let width_before = |char_index: usize| {
                            let glyphs_before =
                                prefix_widths.partition_point(|&(cluster, _)| cluster < char_index);
                            prefix_widths
                                .get(glyphs_before)
                                .map_or(run_width, |&(_, width)| width)
                        };
                        // Whether the glyphs of the text that starts or ends at a place are the
                        // ones of the whole run there (see `GlyphInfo::unsafe_to_break`). Only in
                        // left-to-right text: the parts of a word are measured left-to-right.
                        let safe_to_break = |char_index: usize| {
                            let glyph = shaped.partition_point(|(_, info)| (info.cluster as usize) < char_index);
                            levels.is_empty()
                                && shaped.get(glyph).is_none_or(|(_, info)| {
                                    info.cluster as usize == char_index && !info.unsafe_to_break
                                })
                        };
                        for &char_index in &hyphenation {
                            if char_index == 0 {
                                // A soft hyphen at the start of the text of an element: the word
                                // in front of it is in other elements. The hyphen is one of this
                                // element.
                                if hyphen_at_start {
                                    let hyphen = hyphen_string(text_run.hyphenate_character.as_deref(), font, &text_run.face.fallback, None);
                                    let width = with_shaped_hyphenated("", &hyphen, font, &text_run.face.fallback, None, ("", ""), |glyphs| {
                                        glyphs.iter().map(|(position, _)| i64::from(position.x_advance.0)).sum::<i64>()
                                    });
                                    break_points.push(BreakPoint {
                                        element,
                                        char_index: 0,
                                        advance_before: run_start_advance.px(),
                                        advance_after: run_start_advance.px(),
                                        flags: BreakFlags::new(false, EmergencyBreak::No, false, false, true),
                                        end_width: Pen::default().plus_fixed(width, font_size).px(),
                                        glue_stretch: Px(0.0),
                                        glue_shrink: Px(0.0),
                                        penalty: 50,
                                    });
                                }
                                continue;
                            }
                            if !text_run.text.is_char_boundary(char_index) {
                                continue;
                            }
                            // Only the part of the word in front of the break is shaped again:
                            // a break can be inside of a ligature, which the shaping of the
                            // whole run does not split. Shaping the whole prefix of the run
                            // instead made this quadratic in the length of the run.
                            let prefix = &text_run.text[..char_index];
                            let word_start = prefix.rfind(char::is_whitespace).map_or(0, |index| {
                                index + prefix[index..].chars().next().map_or(1, char::len_utf8)
                            });
                            // The hyphen is shaped with the end of the word, as it is drawn, so that it
                            // is kerned with the letter in front of it: the kern is part of the advance
                            // of that letter.
                            let word_prefix = &prefix[word_start..];
                            let last = prefix.char_indices().next_back().map(|(index, _)| index);
                            let hyphen = hyphen_string(text_run.hyphenate_character.as_deref(), font, &text_run.face.fallback, last);
                            let (prefix_advance, hyphen_width) = with_shaped_hyphenated(
                                word_prefix,
                                &hyphen,
                                font,
                                &text_run.face.fallback,
                                Some(word_start),
                                text_run.face.fallback.context_of(&text_run.text, word_start..char_index),
                                |glyphs| {
                                    let (mut before, mut after) = (0i64, 0i64);
                                    for (position, glyph_info) in glyphs {
                                        let advance = i64::from(position.x_advance.0);
                                        if (glyph_info.cluster as usize) < word_prefix.len() {
                                            before += advance;
                                        } else {
                                            after += advance;
                                        }
                                    }
                                    (before, after)
                                },
                            );
                            let hyphen_width = Pen::default().plus_fixed(hyphen_width, font_size).px();
                            let spaces_in = |range: std::ops::Range<usize>| {
                                own_autospaces
                                    .iter()
                                    .filter(|space| range.contains(&space.start))
                                    .map(|space| i64::from(space.width.0))
                                    .sum::<i64>()
                            };
                            let prefix_width = width_before(word_start) + prefix_advance + spaces_in(word_start..char_index);
                            // The line after the break starts with the rest of the word, shaped
                            // alone too (its first glyph is not kerned with the last one of the
                            // line before, and a ligature across the break is split). The rest
                            // is measured back from the end of the word in the shaping of the
                            // whole run, so that the widths of the two lines add up to it.
                            let word_end = char_index
                                + text_run.text[char_index..]
                                    .find(char::is_whitespace)
                                    .unwrap_or(text_run.text.len() - char_index);
                            let word_end_width = width_before(word_end);
                            let suffix_width = if safe_to_break(char_index) && safe_to_break(word_end) {
                                word_end_width - width_before(char_index)
                            } else {
                                with_shaped(
                                &text_run.text[char_index..word_end],
                                font,
                                &text_run.face.fallback,
                                Some(char_index),
                                text_run.face.fallback.context_of(&text_run.text, char_index..word_end),
                                |glyphs| {
                                    glyphs.iter().map(|(position, _)| i64::from(position.x_advance.0)).sum::<i64>()
                                },
                            ) + spaces_in(char_index..word_end)
                            };
                            break_points.push(BreakPoint {
                                element,
                                char_index: offset(char_index),
                                advance_before: pen_at(prefix_width).px(),
                                advance_after: pen_at(word_end_width - suffix_width).px(),
                                flags: BreakFlags::new(false, EmergencyBreak::No, false, false, true),
                                end_width: hyphen_width,
                                glue_stretch: Px(0.0),
                                glue_shrink: Px(0.0),
                                penalty: 50,
                            });
                        }
                    }
                    // (not where the word may be hyphenated: that is a break already)
                    for point in emergency_points.drain(..) {
                        if !hyphenation.contains(&point.char_index()) {
                            break_points.push(point);
                        }
                    }
                    push_bidi_runs(bidi_runs, index, levels, &glyph_widths, element_start, font_size);
                    push_autospace_ends(&mut autospace_ends, &shaped, own_autospaces, run_start_advance, font_size);
                    // (the glyphs are kept without the spaces: the lines decide which ones they have)
                    remove_autospaces(&mut shaped, own_autospaces);
                    text_run.glyphs = glyph_store.push(&shaped);
                } else if let Some(intrinsic_size) = intrinsic_sizes.get(entity).filter(|size| {
                    // A formula in an atomic inline box (`<math style="display: inline-block">`)
                    // is laid out as a box of its own, like any `inline-block`: it is an atom.
                    !(matches!(size, IntrinsicSize::SizeWithBaseline { .. })
                        && computed_values
                            .get(entity)
                            .is_some_and(|style| style.box_.display.is_atomic_inline()))
                }) {
                    // A `<wbr>` (or a zero width space) in front of the formula. Behind it is no text,
                    // so the break is at the end of its run; not if there is one already, or if
                    // nothing is in front of it on the line.
                    let before = (0..index).rev().find(|&before| {
                        text_runs.get(elements[before]).is_none_or(|run| !run.text.is_empty())
                    });
                    if let Some((before, run)) = before.and_then(|before| Some((before, text_runs.get(elements[before])?)))
                        && run.text.ends_with('\u{200B}')
                        && run.white_space.wraps()
                        && break_points.last().is_some_and(|last| last.advance_after != advance.px())
                    {
                        break_points.push(BreakPoint {
                            element: before as u32,
                            char_index: offset(run.text.len()),
                            advance_before: advance.px(),
                            advance_after: advance.px(),
                            flags: BreakFlags::new(false, EmergencyBreak::No, false, false, false),
                            end_width: Px(0.0),
                            glue_stretch: Px(0.0),
                            glue_shrink: Px(0.0),
                            penalty: 0,
                        });
                    }
                    // (not in vertical text, where a formula is not turned)
                    let breakable = breakable_math.get(entity).filter(|_| {
                        !flow.is_vertical()
                            && computed_values.get(entity).is_some_and(|style| style.text.white_space.wraps())
                    });
                    if let Some(components::BreakableMath(math)) = breakable {
                        formulas.push(push_formula_breaks(break_points, element, advance.px(), math));
                    }
                    advance += intrinsic_size.width().unwrap_or_default();
                    push_bidi_runs(bidi_runs, index, runs_of(index), &[], element_start, Px(0.0));
                    if let Some(run) = bidi_runs.last_mut().filter(|run| run.element == index) {
                        run.advance_end = advance.px();
                    }
                } else if computed_values
                    .get(entity)
                    .map_or(false, |style| style.box_.display.is_atomic_inline())
                {
                    // the width is only known once the box has been laid out
                    atom_offsets.push((entity, advance.px()));
                    atom_elements.push(element);
                    // A line may break in front of and behind an inline-level box even if there
                    // is no space next to it. The break in front is at the end of the previous
                    // element if that already provides a break there.
                    let atom_break = |char_index: usize, advance: Px| BreakPoint {
                        element,
                        char_index: offset(char_index),
                        advance_before: advance,
                        advance_after: advance,
                        flags: BreakFlags::new(false, EmergencyBreak::No, false, false, false),
                        end_width: Px(0.0),
                        glue_stretch: Px(0.0),
                        glue_shrink: Px(0.0),
                        penalty: 0,
                    };
                    // (the white space of the parent decides, not the one of the box itself)
                    let wraps = computed_values
                        .get(entity)
                        .is_none_or(|style| !style.box_.parent_nowrap);
                    // (a no-break character glues the box to the text)
                    if wraps
                        && index > 0
                        && !char_before(&text_runs, index).is_some_and(glues)
                        && break_points.last().is_some_and(|last| {
                            last.advance_after != advance.px() || tab_between(tabs, last, &atom_break(ATOM_BREAK_BEFORE, advance.px()))
                        })
                    {
                        break_points.push(atom_break(ATOM_BREAK_BEFORE, advance.px()));
                    }
                    if wraps && index + 1 < elements.len() && !char_behind(&text_runs, index).is_some_and(glues) {
                        break_points.push(atom_break(ATOM_BREAK_AFTER, advance.px()));
                    }
                    push_bidi_runs(bidi_runs, index, runs_of(index), &[], element_start, Px(0.0));
                } else {
                    push_bidi_runs(bidi_runs, index, runs_of(index), &[], element_start, Px(0.0));
                }
                if let Some(style) = computed_values.get(entity) {
                    if style.box_.line_break == LineBreak::Force {
                        break_points.push(forced_break_point(element, advance.px()));
                    }
                }
            }

            // insert last breakpoint at the end
            let last_element = elements.len() - 1;
            let char_index = if let Some(text_run) = text_runs.get(elements[last_element]) {
                text_run.text.len()
            } else if let Some(formula) = formulas.last().filter(|formula| formula.element as usize == last_element) {
                formula.runs.len()
            } else {
                1
            };

            break_points.push(BreakPoint {
                element: last_element as u32,
                char_index: offset(char_index),
                advance_before: advance.px(),
                advance_after: advance.px(),
                flags: BreakFlags::new(false, EmergencyBreak::No, false, false, false),
                end_width: Px(0.0),
                glue_stretch: Px(0.0),
                glue_shrink: Px(0.0),
                penalty: 0,
            });

            // (a stable sort: the break points at the same place stay in the order they were found)
            sort_break_points(&mut break_points[first..], sorting);
            ties.sort_by_key(|tie| tie.advance);
            // A collapsible space at the start of a line is removed (CSS Text 3, phase 2). Where a
            // forced break is right in front of one, the line behind the break begins behind the
            // space: the break takes the space's advance, so that no empty line is made between
            // them and the line is not as wide as the space that it lost.
            let mut kept = first;
            for index in first..break_points.len() {
                let point = break_points[index];
                let after_forced = kept.cmp(&first).is_gt().then(|| break_points[kept - 1]).filter(|previous| previous.forced());
                if let Some(previous) = after_forced
                    && point.collapsible_space()
                    && point.advance_before == previous.advance_after
                    && !tab_between(tabs, &previous, &point)
                {
                    break_points[kept - 1].advance_after = point.advance_after;
                    continue;
                }
                break_points[kept] = point;
                kept += 1;
            }
            break_points.truncate(kept);
            // A break behind a box is redundant if a space follows it directly. (The ones that
            // are kept move to the front; the next point is read before it is overwritten.)
            let mut kept = first;
            for index in first..break_points.len() {
                let point = break_points[index];
                let redundant = break_points.get(index + 1).is_some_and(|next| {
                    point.char_index() == ATOM_BREAK_AFTER
                        && next.space()
                        && next.advance_before == point.advance_before
                        && !tab_between(tabs, &point, next)
                        && atom_elements.binary_search(&point.element).is_ok()
                });
                if !redundant {
                    break_points[kept] = point;
                    kept += 1;
                }
            }
            break_points.truncate(kept);
            // Spaces in front of a forced break (a new line, or a `<br>`) hang at the end of their
            // line, like the ones in front of the end of the paragraph. A break in front of them
            // would move them to a line of their own, which the forced break then ends: an empty
            // line, if the word before them fills the line. Spaces of elements that follow each
            // other are one sequence, with one break.
            // whether the text in front of a break point ends in a space
            let ends_in_space = |point: BreakPoint| {
                text_runs.get(elements[point.element as usize]).is_some_and(|run| {
                    run.text.get(..point.char_index()).is_some_and(|text| text.ends_with(is_breakable_space))
                })
            };
            let mode_of = |point: &BreakPoint| text_runs.get(elements[point.element as usize]).map_or(WhiteSpace::Normal, |run| run.white_space);
            let mut kept = first;
            for index in first..break_points.len() {
                let mut point = break_points[index];
                while let Some(previous) = kept.checked_sub(1).filter(|&previous| previous > first).map(|previous| break_points[previous]) {
                    let adjoins = !previous.forced()
                        && !tab_between(tabs, &previous, &point)
                        // (no box between them: boxes do not move the pen)
                        && (previous.element + 1..point.element).all(|between| atom_elements.binary_search(&between).is_err());
                    if adjoins && previous.space() && point.forced() && point.advance_before == previous.advance_after {
                        point.end_with_spaces(&previous, mode_of(&previous));
                    } else if adjoins
                        && previous.space()
                        && point.space()
                        && !point.forced()
                        && point.advance_before == previous.advance_after
                    {
                        // (the first space of the second element is stretched like the others, if it
                        // is not a tab)
                        if point.glue_stretch > Px(0.0) {
                            ties.push(Tie {
                                element: point.element,
                                advance: point.advance_before,
                                stretch: point.glue_stretch,
                                shrink: point.glue_shrink,
                            });
                        }
                        let end = if point.end_width > Px(0.0) { point.advance_before + point.end_width } else { previous.advance_before + previous.end_width };
                        point.end_width = end - previous.advance_before;
                        point.advance_before = previous.advance_before;
                        (point.glue_stretch, point.glue_shrink) = (previous.glue_stretch, previous.glue_shrink);
                        point.flags = point.flags.not_collapsible();
                    } else if adjoins
                        && point.forced()
                        && point.advance_before == previous.advance_after
                        && mode_of(&previous) == WhiteSpace::BreakSpaces
                        && ends_in_space(previous)
                    {
                        // (behind the last space of `break-spaces` is only the forced break)
                    } else {
                        break;
                    }
                    kept -= 1;
                }
                break_points[kept] = point;
                kept += 1;
            }
            break_points.truncate(kept);
            ties.sort_by_key(|tie| tie.advance);
            // a space at the end of the paragraph hangs: it is not part of the width of the
            // last line (nor of the intrinsic width), or only if it fits, if it is preserved
            let count = break_points.len();
            if count - first >= 2 {
                let (before, last) = (break_points[count - 2], break_points[count - 1]);
                let only_space = before.element == last.element
                    && text_runs
                        .get(elements[last.element as usize])
                        .is_some_and(|run| {
                            run.text.get(before.char_index()..).is_some_and(|rest| rest.chars().all(is_breakable_space))
                        });
                if before.space() && !before.forced() && only_space && before.advance_after == last.advance_before {
                    let end = &mut break_points[count - 1];
                    end.end_with_spaces(&before, mode_of(&before));
                    // (a break in front of the space would only leave a line without content)
                    break_points.remove(count - 2);
                } else if !before.forced()
                    && only_space
                    && before.advance_after == last.advance_before
                    && mode_of(&before) == WhiteSpace::BreakSpaces
                    && ends_in_space(before)
                {
                    break_points.remove(count - 2);
                }
            }

            // A forced break at the very end of the paragraph (`x<br>`, or a new line that ends
            // the text) ends the last line that has content: it does not start another, empty
            // line, which would have no height (CSS 2.1, 9.4.2: line boxes without content are
            // treated as zero-height). The line then ends where the break was.
            let count = break_points.len();
            if count - first >= 3 {
                let (before, last) = (break_points[count - 2], break_points[count - 1]);
                // (the break is behind the last element: boxes do not move the pen, so the
                // advance does not tell whether something follows)
                // (an empty inline box, like the target of a link, has a run without text. Its margins,
                // borders and padding are runs with a character, and do start a line.)
                let element = before.element as usize;
                let at_end = text_runs.get(elements[element]).is_none_or(|run| before.char_index() >= run.text.len())
                    && elements[element + 1..].iter().all(|&entity| {
                        text_runs.get(entity).is_some_and(|run| {
                            run.bidi_control
                                || run.text.is_empty()
                                || run.text.trim_matches(is_breakable_space).is_empty()
                                    && computed_values
                                        .get(entity)
                                        .is_none_or(|style| !style.text.white_space.preserves_spaces())
                        })
                    });
                if before.forced() && at_end && before.advance_after == last.advance_before {
                    let end = &mut break_points[count - 1];
                    end.advance_before = before.advance_before;
                    end.end_width = before.end_width;
                    end.flags.0 |= before.flags.0 & BreakFlags::SPACE;
                    break_points.remove(count - 2);
                    *behind_last_break = Some(element + 1);
                }
            }

            // A line that breaks at a space of `text-autospace` ends in front of it, and the next one
            // starts behind it, like at a space that is removed.
            for point in &mut break_points[first + 1..] {
                if autospace_ends.is_empty() || point.space() || point.forced() || point.hyphen() {
                    continue;
                }
                let at = autospace_ends.partition_point(|&(_, end)| end < point.advance_before);
                if let Some(&(start, end)) = autospace_ends.get(at).filter(|(start, _)| *start <= point.advance_before) {
                    (point.advance_before, point.advance_after) = (start, end);
                }
            }

            // what may hang at the start and at the end of the lines: only in text that is set
            // from left to right
            use crate::style::properties::specified::TextSpacingTrim;
            // (`trim-all` trims in the text, and `space-all` does not trim)
            let trims = !matches!(spacing_trim, TextSpacingTrim::SpaceAll | TextSpacingTrim::TrimAll)
                && elements.iter().any(|&entity| text_runs.get(entity).is_some_and(|run| !run.text.is_ascii()));
            if (!hanging.is_none() || trims) && bidi_runs.is_empty() && !*base_rtl && later_paragraphs.is_empty() {
                *hangs = hanging_glyphs(
                    *hanging,
                    if trims { Some(*spacing_trim) } else { None },
                    elements,
                    &break_points[first..],
                    &text_runs,
                    &font_map,
                    &mut measuring,
                );
                if hangs.iter().all(|hang| *hang == Hang::default()) {
                    hangs.clear();
                }
            }
            if elements.iter().any(|&entity| text_runs.get(entity).is_some_and(|run| run.face.fallback.letter_spacing != 0.0)) {
                edge_spacings.extend(break_points[first..].iter().map(|point| edge_spacing_at(point, elements, atom_elements, &text_runs)));
            }
            *range = BreakRange { start: first as u32, end: break_points.len() as u32 };
        }
    }
}

/// Adds the break points of a formula that starts at the advance `start`. A line that breaks there
/// loses the space behind the operator. The penalties are the ones of plain TeX (`\relpenalty` and
/// `\binoppenalty`), so a formula is only broken where the text around it leaves no good line.
fn push_formula_breaks(
    break_points: &mut Vec<BreakPoint>,
    element: u32,
    start: Px,
    math: &formel::host::PreparedMath<Entity>,
) -> Formula {
    use formel::host::{BreakClass, BreakPreference};
    let mut runs = Vec::with_capacity(math.runs());
    let mut run_start = Px(0.0);
    let mut add_run = |start: Px, end: Px| {
        let run = runs.len();
        let metrics = math.measure(run..run + 1).expect("every run can be measured");
        runs.push(FormulaRun { start, end, ascent: metrics.ascent, descent: metrics.descent });
    };
    for point in math.breakpoints() {
        let end = math.width(0..point.cursor).expect("a break point is behind a run");
        let next = Px(end + point.discarded_space());
        let end = Px(end);
        add_run(run_start, end);
        run_start = next;
        let forced = point.preference == BreakPreference::Newline;
        let penalty = match (point.preference, point.class) {
            (BreakPreference::Newline | BreakPreference::Good, _) => 0,
            (BreakPreference::Bad, _) => 2000,
            (BreakPreference::Auto, BreakClass::Relation) => 500,
            (BreakPreference::Auto, BreakClass::Binary | BreakClass::Space) => 700,
        };
        let flags = BreakFlags::new(forced, EmergencyBreak::No, false, false, false);
        break_points.push(BreakPoint {
            element,
            char_index: offset(point.cursor),
            advance_before: start + end,
            advance_after: start + next,
            flags: if forced { flags } else { flags.in_formula() },
            end_width: Px(0.0),
            glue_stretch: Px(0.0),
            glue_shrink: Px(0.0),
            penalty,
        });
    }
    add_run(run_start, Px(math.width(0..math.runs()).expect("a formula has a run")));
    Formula { element, runs }
}

/// The break point that `overflow-wrap` adds in front of the cluster at `cluster` of a text, if
/// it adds one: between two grapheme clusters of a word (of two runs, at the start of a run: `before_run`
/// is the last character of the run in front of it), not next to a space or a new line (which
/// are breaks, or are not), and not where the bidi level changes (see `inter_letter`).
fn emergency_break_point(
    kind: EmergencyBreak,
    element: u32,
    text: &str,
    cluster: usize,
    advance: Px,
    levels: &[(usize, usize, u8)],
    last: &mut usize,
    before_run: Option<char>,
    break_spaces: bool,
) -> Option<BreakPoint> {
    if kind == EmergencyBreak::No || cluster == *last || !text.is_char_boundary(cluster) {
        return None;
    }
    let is_gap = |ch: char| is_breakable_space(ch) || ch == '\n';
    // (at the start of a run, the character is the last one of the run in front of it)
    let before = text[..cluster].chars().next_back().or(before_run)?;
    let after = text[cluster..].chars().next()?;
    // (`break-spaces` lets the first space of a sequence be on the next line)
    let before_space = break_spaces && is_breakable_space(after);
    if is_gap(before) || is_gap(after) && !before_space || levels.iter().any(|&(start, end, _)| start == cluster || end == cluster) {
        return None;
    }
    // A mark stays with its base, also where the font has a glyph cluster of its own for it (as
    // for the second vowel sign on a Tamil letter).
    let is_boundary = before.is_ascii() && after.is_ascii()
        || cluster == 0
        || GraphemeCursor::new(cluster, text.len(), true).is_boundary(text, 0).unwrap_or(true);
    if !is_boundary {
        return None;
    }
    *last = cluster;
    Some(BreakPoint {
        element,
        char_index: offset(cluster),
        advance_before: advance,
        advance_after: advance,
        flags: BreakFlags::new(false, kind, false, false, false),
        end_width: Px(0.0),
        glue_stretch: Px(0.0),
        glue_shrink: Px(0.0),
        penalty: 0,
    })
}

/// The break point that a `<br>` is, at the start of its element.
fn forced_break_point(element: u32, advance: Px) -> BreakPoint {
    BreakPoint {
        element,
        char_index: 0,
        advance_before: advance,
        advance_after: advance,
        flags: BreakFlags::new(true, EmergencyBreak::No, false, false, false),
        end_width: Px(0.0),
        glue_stretch: Px(0.0),
        glue_shrink: Px(0.0),
        penalty: -10_000,
    }
}

/// The break point between two letters of a text (not at a space): where a justified line is
/// stretched if one of the letters is Chinese, Japanese or Korean.
fn letter_break_point(
    element: u32,
    text: &str,
    cluster: usize,
    advance: Px,
    levels: &[(usize, usize, u8)],
    font_size: Px,
) -> BreakPoint {
    // Not at a change of the bidi level, where the gap would be between two pieces of the line
    // (see `shape_piece`).
    let inter_letter = is_justified_between(text, cluster)
        && !levels.iter().any(|&(start, end, _)| start == cluster || end == cluster);
    BreakPoint {
        element,
        char_index: offset(cluster),
        advance_before: advance,
        advance_after: advance,
        flags: BreakFlags::new(false, EmergencyBreak::No, false, inter_letter, false),
        end_width: Px(0.0),
        glue_stretch: if inter_letter { font_size / 8.0 } else { Px(0.0) },
        glue_shrink: Px(0.0),
        penalty: 0,
    }
}

/// The `overflow-wrap` of a text as the kind of its emergency breaks.
fn emergency_kind(style: Option<&ComputedValues>, wraps: bool) -> EmergencyBreak {
    use crate::style::properties::specified::OverflowWrap;
    let Some(text) = style.map(|style| &style.text) else { return EmergencyBreak::No };
    match text.overflow_wrap {
        // (`word-break: break-word` is `overflow-wrap: anywhere`, whatever `overflow-wrap` is)
        _ if text.word_break == WordBreak::BreakWord && wraps => EmergencyBreak::Anywhere,
        OverflowWrap::BreakWord if wraps => EmergencyBreak::BreakWord,
        OverflowWrap::Anywhere if wraps => EmergencyBreak::Anywhere,
        _ => EmergencyBreak::No,
    }
}

/// A text run that is shaped together with the ones next to it.
struct GroupedRun {
    glyphs: Vec<(super::text::GlyphPosition, super::text::GlyphInfo)>,
    /// The text that it joins to: see `TextFonts::neighbours`.
    neighbours: Option<std::sync::Arc<(String, String)>>,
}

/// The glyphs of the text runs of a paragraph that are shaped together with the runs next to
/// them, by the index of the run in `elements` (the others are shaped on their own).
///
/// Text in different elements that is set the same way (the same font, size, spacing, features
/// and language) is one text for shaping: it is kerned and joined (Arabic) across the places where
/// the elements meet, as the CSS Text specification asks for when the boundary of an inline box
/// changes nothing that shapes. A ligature across the boundary is not formed (other engines form
/// it and paint each part in the colour of its element, which needs the place inside of the glyph
/// where the elements meet: the ligature carets of the font, `GDEF`). The glyphs of a group of such runs are shaped as one
/// text and cut where the runs meet, so that every run has its own glyphs (with the clusters
/// relative to its text) as if it had been shaped alone. If a glyph is not within one run (a
/// ligature or another cluster across the boundary), the ligatures of that cluster are switched off,
/// and if it is still not within one run, the group is shaped run by run.
///
/// `plain` says which runs may be shaped with others (not a leader, a `<br>` or text that keeps
/// its new lines), and `levels` gives the bidi level runs of a run.
fn shape_across_elements<'l>(
    elements: &[Entity],
    text_runs: &impl GenericReadStorage<Component = components::TextRun>,
    plain: &[bool],
    levels: impl Fn(usize) -> &'l [(usize, usize, u8)],
    font_map: &FontMap,
) -> HashMap<usize, GroupedRun> {
    let mut shaped = HashMap::new();
    let mut start = 0;
    while start < elements.len() {
        let Some(first) = text_runs.get(elements[start]).filter(|run| plain[start] && !run.text.is_empty()) else {
            start += 1;
            continue;
        };
        // the runs after it that shape with it
        let mut end = start + 1;
        while end < elements.len()
            && plain[end]
            && text_runs.get(elements[end]).is_some_and(|run| {
                !run.text.is_empty()
                    && run.face.font_name == first.face.font_name
                    && run.face.font_size == first.face.font_size
            })
        {
            end += 1;
        }
        if end - start >= 2 {
            if let Some(runs) = shape_group(&elements[start..end], text_runs, |index| levels(start + index), font_map) {
                for (index, run) in runs.into_iter().enumerate() {
                    shaped.insert(start + index, run);
                }
            }
        }
        start = end;
    }
    shaped
}

/// The glyphs of every run of a group of runs that shape as one text (see
/// [`shape_across_elements`]), or `None` if they do not.
fn shape_group<'l>(
    elements: &[Entity],
    text_runs: &impl GenericReadStorage<Component = components::TextRun>,
    levels: impl Fn(usize) -> &'l [(usize, usize, u8)],
    font_map: &FontMap,
) -> Option<Vec<GroupedRun>> {
    let runs: Vec<&components::TextRun> = elements.iter().map(|&entity| text_runs.get(entity)).collect::<Option<_>>()?;
    let parts: Vec<(&crate::layout::text::fallback::TextFonts, usize)> =
        runs.iter().map(|run| (&run.face.fallback, run.text.len())).collect();
    let fonts = crate::layout::text::fallback::TextFonts::merged(&parts)?;
    let font = font_map.get(&runs[0].face.font_name)?;

    // the text of the group, where its runs start in it, and its bidi level runs
    let mut text = String::new();
    let mut starts = Vec::with_capacity(runs.len());
    let mut level_runs: Vec<(usize, usize, u8)> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        let offset = text.len();
        starts.push(offset);
        text.push_str(&run.text);
        for &(from, to, level) in levels(index) {
            match level_runs.last_mut() {
                // (the same direction continues over the boundary)
                Some(last) if last.1 == from + offset && last.2 == level => last.1 = to + offset,
                _ => level_runs.push((from + offset, to + offset, level)),
            }
        }
    }
    let mut glyphs = Vec::new();
    super::text::shape_with_levels_into(&text, 0, &level_runs, font, &fonts, &mut glyphs);

    // A cluster across the boundary of two runs (a ligature such as `fi` in `f<span>i</span>`)
    // has no glyph that belongs to one run. The text is shaped again without the ligatures of
    // those clusters, so that the kerning and the joining across the boundary, and the ligatures
    // elsewhere, stay.
    let straddling: Vec<(usize, usize)> = {
        let mut clusters: Vec<usize> = glyphs.iter().map(|(_, info)| info.cluster as usize).collect();
        clusters.sort_unstable();
        clusters.dedup();
        starts[1..]
            .iter()
            .filter_map(|&boundary| {
                let index = clusters.partition_point(|&cluster| cluster <= boundary).checked_sub(1)?;
                (clusters[index] < boundary).then(|| (clusters[index], clusters.get(index + 1).copied().unwrap_or(text.len())))
            })
            .collect()
    };
    if !straddling.is_empty() {
        let mut fonts = fonts;
        fonts.no_ligatures = straddling.into();
        glyphs.clear();
        super::text::shape_with_levels_into(&text, 0, &level_runs, font, &fonts, &mut glyphs);
    }

    // The glyphs of every run. A run starts at a cluster, or the group is not cut there.
    let mut cut: Vec<Vec<(super::text::GlyphPosition, super::text::GlyphInfo)>> = vec![Vec::new(); runs.len()];
    for (position, info) in glyphs {
        let index = starts.partition_point(|&start| start <= info.cluster as usize) - 1;
        cut[index].push((position, super::text::GlyphInfo { cluster: info.cluster - starts[index] as u32, ..info }));
    }
    for (index, run_glyphs) in cut.iter_mut().enumerate() {
        match run_glyphs.first_mut() {
            None => return None,
            // (a cluster that starts in the run in front of it)
            Some((_, first)) if first.cluster != 0 => return None,
            // The text of the run is shaped in the context of the one in front of it: its glyphs are
            // not shaped again without it (the glyph of a letter that joins to the letter in front,
            // or has a kern with it, would change).
            Some((_, first)) if index > 0 => first.unsafe_to_break = false,
            Some(_) => {}
        }
    }
    // What a run joins to on both sides: a few characters are enough (harfbuzz looks at five), and
    // text of another direction is shaped apart.
    const CONTEXT: usize = 5;
    let joined = |boundary: usize| -> std::ops::Range<usize> {
        if level_runs.is_empty() {
            return 0..text.len();
        }
        level_runs
            .iter()
            .find(|&&(from, to, _)| from < boundary && boundary < to)
            .map_or(boundary..boundary, |&(from, to, _)| from..to)
    };
    let ends = starts[1..].iter().copied().chain([text.len()]);
    let neighbours: Vec<_> = starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| {
            let before = &text[joined(start).start..start];
            let after = &text[end..joined(end).end];
            // (kept only where letters of more than one byte meet: ASCII does not join)
            let before = if before.ends_with(|ch: char| !ch.is_ascii()) { before } else { "" };
            let after = if after.starts_with(|ch: char| !ch.is_ascii()) { after } else { "" };
            let from = before.char_indices().rev().take(CONTEXT).last().map_or(0, |(at, _)| at);
            let to = after.char_indices().nth(CONTEXT).map_or(after.len(), |(at, _)| at);
            (!before.is_empty() || !after.is_empty())
                .then(|| std::sync::Arc::new((before[from..].to_owned(), after[..to].to_owned())))
        })
        .collect();
    Some(cut.into_iter().zip(neighbours).map(|(glyphs, neighbours)| GroupedRun { glyphs, neighbours }).collect())
}

/// The spaces of `text-autospace` in the element `index`.
fn autospaces_of(autospaces: &[Autospace], index: usize) -> &[Autospace] {
    let start = autospaces.partition_point(|space| space.element < index);
    let end = autospaces.partition_point(|space| space.element <= index);
    &autospaces[start..end]
}

/// The glyph in logical order that the space is added to: the last one of its ideograph if it is
/// behind that, and else the first one.
fn autospace_glyph(
    glyphs: &[(super::text::GlyphPosition, super::text::GlyphInfo)],
    space: &Autospace,
    offset: usize,
) -> Option<usize> {
    let index_of = |byte: usize| glyphs.partition_point(|(_, info)| (info.cluster as usize) + offset < byte);
    let (first, end) = (index_of(space.start), index_of(space.end));
    (first < end).then(|| if space.behind { end - 1 } else { first })
}

/// Adds the spaces to the advances of `glyphs` of the text `range` (`sign` 1), or takes them out (-1).
/// The clusters of the glyphs are relative to the start of the range.
fn add_autospaces(
    glyphs: &mut [(super::text::GlyphPosition, super::text::GlyphInfo)],
    autospaces: &[Autospace],
    range: std::ops::Range<usize>,
    sign: i32,
) {
    for space in autospaces.iter().filter(|space| range.contains(&space.start)) {
        if let Some(index) = autospace_glyph(glyphs, space, range.start) {
            glyphs[index].0.x_advance.0 += sign * space.width.0;
        }
    }
}

/// Takes the spaces out of the advances of the glyphs of a whole text.
fn remove_autospaces(glyphs: &mut [(super::text::GlyphPosition, super::text::GlyphInfo)], autospaces: &[Autospace]) {
    add_autospaces(glyphs, autospaces, 0..usize::MAX, -1);
}

/// Appends where the spaces of a text start and end to `ends`, as advances. `glyphs` are those of
/// the text with the spaces, which starts at `start`.
fn push_autospace_ends(
    ends: &mut Vec<(Px, Px)>,
    glyphs: &[(super::text::GlyphPosition, super::text::GlyphInfo)],
    autospaces: &[Autospace],
    start: Pen,
    font_size: Px,
) {
    let (mut fixed, mut summed) = (0i64, 0);
    for space in autospaces {
        let Some(glyph) = autospace_glyph(glyphs, space, 0) else { continue };
        let end = if space.behind { glyph + 1 } else { glyph };
        fixed += glyphs[summed..end].iter().map(|(position, _)| i64::from(position.x_advance.0)).sum::<i64>();
        summed = end;
        let width = i64::from(space.width.0);
        let (from, to) = if space.behind { (fixed - width, fixed) } else { (fixed, fixed + width) };
        ends.push((start.plus_fixed(from, font_size).px(), start.plus_fixed(to, font_size).px()));
    }
}

/// Whether a text run is text, and not one that only stands for an edge of an inline box or a bidi
/// control.
fn text_beside(run: &components::TextRun) -> bool {
    !run.text.is_empty() && !run.bidi_control && run.inline_edge.is_none()
}

/// The letter spacing next to a break point (see [`EdgeSpacing`]).
fn edge_spacing_at(
    point: &BreakPoint,
    elements: &[Entity],
    atom_elements: &[u32],
    text_runs: &impl GenericReadStorage<Component = components::TextRun>,
) -> EdgeSpacing {
    let mut spacing = EdgeSpacing::default();
    let element = point.element as usize;
    let is_atom = atom_elements.binary_search(&point.element).is_ok();
    let of = |run: &components::TextRun, ch: char| run.face.fallback.half_spacing(ch, run.face.font_size);

    // the first character behind the break: a box or a leader in front of it is the start
    let mut start = point.char_index();
    let first = if is_atom && start >= ATOM_BREAK_AFTER { element + 1 } else { element };
    for index in first..elements.len() {
        let from = if index == element { std::mem::take(&mut start) } else { 0 };
        let Some(run) = text_runs.get(elements[index]).filter(|run| run.leader.is_none()) else { break };
        if !text_beside(run) {
            continue;
        }
        let mut characters = run.text[from.min(run.text.len())..].char_indices().filter(|&(_, ch)| {
            // (a space behind a forced break is removed)
            !is_invisible_formatting(ch) && (run.white_space.preserves_spaces() || !is_breakable_space(ch))
        });
        if let Some((at, ch)) = characters.next() {
            (spacing.start, spacing.start_place) = (of(run, ch), (index, from + at));
            break;
        }
    }

    // the last character in front of it
    if point.hyphen() {
        if let Some(run) = text_runs.get(elements[element]) {
            (spacing.end, spacing.end_place) = (of(run, '-'), (element, point.char_index()));
        }
        return spacing;
    }
    if is_atom && point.char_index() >= ATOM_BREAK_AFTER {
        return spacing;
    }
    for index in (0..if is_atom { element } else { element + 1 }).rev() {
        let Some(run) = text_runs.get(elements[index]).filter(|run| run.leader.is_none()) else { break };
        if !text_beside(run) {
            continue;
        }
        let end = if index == element { point.char_index().min(run.text.len()) } else { run.text.len() };
        let mut text = &run.text[..end];
        if index == element && point.forced() {
            text = text.strip_suffix('\n').unwrap_or(text);
        }
        // (the spaces that hang behind the line, or are removed, are not on it)
        let keeps_spaces = matches!(run.white_space, WhiteSpace::Pre | WhiteSpace::BreakSpaces)
            || run.white_space.preserves_spaces() && point.end_space_inside() > Px(0.0);
        let mut characters =
            text.char_indices().rev().filter(|&(_, ch)| !is_invisible_formatting(ch) && (keeps_spaces || !is_breakable_space(ch)));
        if let Some((at, ch)) = characters.next() {
            // (the half is on the side of the whole cluster: its first character says whether)
            let at = text[..at + ch.len_utf8()].grapheme_indices(true).next_back().map_or(at, |(at, _)| at);
            let ch = text[at..].chars().next().unwrap_or(ch);
            (spacing.end, spacing.end_place) = (of(run, ch), (index, at));
            break;
        }
    }
    spacing
}

/// The width of a glyph that may hang at every break point (see [`Hang`]).
fn hanging_glyphs(
    hanging: crate::style::properties::specified::HangingPunctuation,
    trim: Option<crate::style::properties::specified::TextSpacingTrim>,
    elements: &[Entity],
    break_points: &[BreakPoint],
    text_runs: &impl GenericReadStorage<Component = components::TextRun>,
    font_map: &FontMap,
    scratch: &mut TextOps,
) -> Vec<Hang> {
    use crate::style::properties::specified::{HangingEnd, HangingPunctuation};

    // The width of a character in the font of the run: shaped alone, so without the kerning
    // with its neighbours, and with the blank half trimmed (`halt`, or `vhal` for upright glyphs
    // in vertical lines) if `trimmed`. (Its operators go into `scratch`, which keeps its room for
    // the next character.)
    let mut measure = |entity: Entity, ch: char, trimmed: bool| -> Px {
        use crate::style::properties::font_features::Feature;
        use crate::style::properties::specified::TextSpacingTrim;
        let Some(run) = text_runs.get(entity) else { return Px(0.0) };
        let Some(font) = font_map.get(&run.face.font_name) else { return Px(0.0) };
        let mut fonts = run.face.fallback.clone();
        // (the trimming of the neighbours is not what is measured)
        fonts.spacing_trim = TextSpacingTrim::SpaceAll;
        if trimmed {
            let upright = fonts.orientation.is_some_and(|orientation| {
                super::writing_mode::is_upright(ch, orientation)
            });
            let half: Feature = if upright { (*b"vhal", 1) } else { (*b"halt", 1) };
            fonts.features = fonts.features.iter().copied().chain([half]).collect();
        }
        scratch.reset();
        let mut text = [0u8; 4];
        // (the letter spacing on its outer side is not on the line)
        Px(0.0) - fonts.half_spacing(ch, run.face.font_size) + shape_piece_in_flow(
            ch.encode_utf8(&mut text),
            font,
            &fonts,
            None,
            run.face.font_size,
            Px(0.0),
            &[],
            false,
            None,
            None,
            scratch,
        )
    };
    let mut width_of = |measure: &mut dyn FnMut(Entity, char, bool) -> Px, entity: Entity, ch: char| measure(entity, ch, false);
    // What `text-spacing-trim` trims of `ch` at the start or the end of a line: its width less
    // its width with the blank half trimmed, which is 0 for a font that has no such feature
    // (proportional punctuation is not trimmed).
    let trimmed_width = |measure: &mut dyn FnMut(Entity, char, bool) -> Px, entity: Entity, ch: char| {
        (measure(entity, ch, false) - measure(entity, ch, true)).max(Px(0.0))
    };
    let mut hangs = vec![Hang::default(); break_points.len()];

    // `first`: the first character of the paragraph
    if hanging.first {
        let first = elements.iter().find_map(|&entity| {
            let run = text_runs.get(entity)?;
            run.text.chars().next().map(|ch| (entity, ch))
        });
        // (the first element has to be text: a box in front of it is the start of the line)
        if let (Some((entity, ch)), Some(&first_element)) = (first, elements.first()) {
            if entity == first_element && HangingPunctuation::is_opening(ch) {
                hangs[0].start = width_of(&mut measure, entity, ch);
            }
        }
    }

    // the character in front of a place in the text of a run: skipping the spaces, and going back
    // to the runs in front of it if there are only spaces
    let char_before = |element: u32, byte: usize| -> Option<(Entity, char)> {
        let mut element = element as usize;
        let mut end = byte;
        loop {
            let run = text_runs.get(elements[element])?;
            let text = run.text.get(..end.min(run.text.len()))?;
            if let Some(ch) = text.trim_end_matches(is_breakable_space).chars().next_back() {
                return Some((elements[element], ch));
            }
            // (a run of spaces only: what is in front of it)
            element = element.checked_sub(1)?;
            end = text_runs.get(elements[element])?.text.len();
        }
    };

    // `text-spacing-trim`: what is trimmed at the start of the line that starts at a break point,
    // when its first character is a fullwidth opening bracket. (What follows a closing bracket
    // is trimmed in the text already, which counts as trimmed here.)
    if let Some(trim) = trim {
        use crate::style::properties::specified::{PunctuationClass, TextSpacingTrim, collapses_against};
        let char_after = |element: u32, byte: usize| -> Option<(Entity, char, Option<char>)> {
            let mut element = element as usize;
            let mut start = byte;
            loop {
                let run = text_runs.get(*elements.get(element)?)?;
                let text = run.text.get(start.min(run.text.len())..)?;
                if let Some(ch) = text.trim_start_matches(is_breakable_space).chars().next() {
                    let before = run.text[..run.text.len() - text.trim_start_matches(is_breakable_space).len()]
                        .chars()
                        .next_back()
                        .or_else(|| run.face.fallback.neighbours.as_deref().and_then(|(prev, _)| prev.chars().next_back()));
                    return Some((elements[element], ch, before));
                }
                // (a run of spaces only: what follows it)
                element += 1;
                start = 0;
            }
        };
        for (index, break_point) in break_points.iter().enumerate().take(break_points.len().saturating_sub(1)) {
            let Some((entity, ch, before)) = char_after(break_point.element, break_point.char_index()) else { continue };
            if TextSpacingTrim::class(ch) == Some(PunctuationClass::Opening) && !collapses_against(ch, before, None) {
                hangs[index].trim_start = trimmed_width(&mut measure, entity, ch);
            }
        }
        // the end of the line: the character in front of the break point, a closing bracket, a
        // stop, a comma or a colon
        for (index, break_point) in break_points.iter().enumerate().skip(1) {
            if break_point.hyphen() {
                continue;
            }
            let Some((entity, ch)) = char_before(break_point.element, break_point.char_index()) else { continue };
            if TextSpacingTrim::class(ch) == Some(PunctuationClass::Closing) {
                hangs[index].trim_end = trimmed_width(&mut measure, entity, ch);
            }
        }
    }

    let last = break_points.len().saturating_sub(1);
    for (index, break_point) in break_points.iter().enumerate().skip(1) {
        if hanging.end != HangingEnd::None && break_point.hyphen() {
            // the hyphen of a hyphenated word: a glyph of its own at the end of the line
            let run = text_runs.get(elements[break_point.element as usize]);
            let outer = run.map_or(Px(0.0), |run| run.face.fallback.half_spacing('-', run.face.font_size));
            hangs[index].end = break_point.hyphen_width() - outer;
            continue;
        }
        let Some((entity, ch)) = char_before(break_point.element, break_point.char_index()) else { continue };
        if hanging.end != HangingEnd::None && HangingPunctuation::is_stop_or_comma(ch) {
            hangs[index].end = width_of(&mut measure, entity, ch);
        } else if hanging.last && index == last && HangingPunctuation::is_closing(ch) {
            hangs[index].closing = width_of(&mut measure, entity, ch);
        }
    }
    hangs
}

/// Appends the bidi runs of the element at `index` (with the level runs `levels` of its text) to
/// `bidi_runs`. `glyph_widths` are the glyphs of the text in logical order as `(cluster,
/// advance)` in a font of `font_size`, and `element_start` is the advance at the start of the
/// element. The advances are summed up like those of the break points (`Pen::plus_fixed`).
fn push_bidi_runs(
    bidi_runs: &mut Vec<BidiRun>,
    index: usize,
    levels: &[(usize, usize, u8)],
    glyph_widths: &[(usize, Fixed)],
    element_start: Pen,
    font_size: Px,
) {
    let mut fixed: i64 = 0;
    let mut glyphs = glyph_widths.iter().peekable();
    for &(start, end, level) in levels {
        let advance_start = element_start.plus_fixed(fixed, font_size).px();
        while let Some(&&(cluster, width)) = glyphs.peek() {
            if cluster >= end {
                break;
            }
            fixed += i64::from(width.0);
            glyphs.next();
        }
        bidi_runs.push(BidiRun {
            element: index,
            start,
            end,
            level,
            advance_start,
            advance_end: element_start.plus_fixed(fixed, font_size).px(),
        });
    }
}

/// The hyphenation dictionaries of the languages of a document, loaded when they are first
/// needed. Only the dictionaries that are embedded into Umbruch (Cargo features `embed_*` of the
/// `hyphenation` crate, currently US English) are available. The hyphenation points of the short
/// words that were looked up are kept: words repeat, and the dictionary allocates for every lookup.
#[derive(Default)]
struct HyphenationDictionaries {
    dictionaries: HashMap<Language, Option<Standard>>,
    /// The points of a word of at most [`MAX_CACHED_WORD`] bytes (see `word_key`) in a language.
    words: HashMap<(Language, [u8; MAX_CACHED_WORD]), WordPoints>,
}

/// The longest word (in bytes) whose hyphenation points are kept. Longer words are rarer, and
/// their dictionary lookups are not kept.
const MAX_CACHED_WORD: usize = 32;

/// The key of `word` in the kept points: its bytes, padded with zeros. A word that is longer than
/// [`MAX_CACHED_WORD`], or that has a zero byte (which the padding could not tell apart), has none.
fn word_key(word: &str) -> Option<[u8; MAX_CACHED_WORD]> {
    let bytes = word.as_bytes();
    if bytes.len() > MAX_CACHED_WORD || bytes.contains(&0) {
        return None;
    }
    let mut key = [0; MAX_CACHED_WORD];
    key[..bytes.len()].copy_from_slice(bytes);
    Some(key)
}

/// The most hyphenation points that a word has. A word of a dictionary has far fewer (a long
/// German compound has about 15); the points of a word that has more are its first ones.
const MAX_WORD_POINTS: usize = 24;

/// The hyphenation points of a word: byte offsets in it, at most [`MAX_WORD_POINTS`], in place.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct WordPoints {
    offsets: [u32; MAX_WORD_POINTS],
    len: u8,
}

impl WordPoints {
    const NONE: WordPoints = WordPoints { offsets: [0; MAX_WORD_POINTS], len: 0 };

    /// The first [`MAX_WORD_POINTS`] of `offsets`.
    fn of(offsets: impl IntoIterator<Item = usize>) -> WordPoints {
        let mut points = WordPoints::NONE;
        for offset in offsets.into_iter().take(MAX_WORD_POINTS) {
            points.offsets[usize::from(points.len)] = offset as u32;
            points.len += 1;
        }
        points
    }

    fn as_slice(&self) -> &[u32] {
        &self.offsets[..usize::from(self.len)]
    }

    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.as_slice().iter().map(|&offset| offset as usize)
    }
}

impl HyphenationDictionaries {
    /// Loads the dictionary of `language` if it has not been.
    fn load(&mut self, language: Language) {
        self.dictionaries.entry(language).or_insert_with(|| {
            Standard::from_embedded(language).ok().or_else(|| {
                // British English is hyphenated as American English without its dictionary
                (language == Language::EnglishGB)
                    .then(|| Standard::from_embedded(Language::EnglishUS).ok())
                    .flatten()
            })
        });
    }

    /// The dictionary for text in `lang`. Text of an unknown language is hyphenated as English,
    /// text in a language without a dictionary not at all.
    fn get(&mut self, lang: &crate::style::properties::computed::Language) -> Option<&Standard> {
        let language = hyphenation_language(lang)?;
        self.load(language);
        self.dictionaries[&language].as_ref()
    }

    /// The byte offsets in `word` of the hyphenation points that leave enough characters on both
    /// sides (see `limit_hyphenation_chars`), in text in `lang`, with the limits of
    /// `hyphenate-limit-chars` (the word, before and after).
    fn points(
        &mut self,
        lang: &crate::style::properties::computed::Language,
        word: &str,
        limits: (usize, usize, usize),
    ) -> WordPoints {
        // a word that is too short has no points: the dictionary does not need to be asked
        if word.chars().count() < limits.0 {
            return WordPoints::NONE;
        }
        let Some(language) = hyphenation_language(lang) else {
            return WordPoints::NONE;
        };
        self.load(language);
        // (the points of the dictionary are kept: the limits are not the same for all text)
        let dictionary = self.dictionaries[&language].as_ref();
        let lookup = || match dictionary {
            Some(dictionary) => WordPoints::of(dictionary.hyphenate(word).breaks),
            None => WordPoints::NONE,
        };
        let points = match word_key(word) {
            Some(key) => *self.words.entry((language, key)).or_insert_with(lookup),
            None => lookup(),
        };
        limit_hyphenation_chars(word, points, limits)
    }
}

// The shortest word that is hyphenated, and the fewest characters in front of and after the
// hyphen, are the ones of `hyphenate-limit-chars`, which is `auto` (5 2 2, as in browsers) by
// default (`HyphenateLimitChars::AUTO`). Words are not broken after a single letter, which looks as
// bad as it reads.
// https://www.w3.org/TR/css-text-4/#hyphenate-char-limits

/// The hyphenation points of `word` (byte offsets) that leave enough characters on both sides.
fn limit_hyphenation_chars(word: &str, breaks: WordPoints, limits: (usize, usize, usize)) -> WordPoints {
    let (minimum, minimum_before, minimum_after) = limits;
    let length = word.chars().count();
    if length < minimum {
        return WordPoints::NONE;
    }
    WordPoints::of(breaks.iter().filter(|&offset| {
        let before = word[..offset].chars().count();
        before >= minimum_before && length - before >= minimum_after
    }))
}

/// The language of the hyphenation dictionaries for text in `lang`.
fn hyphenation_language(lang: &crate::style::properties::computed::Language) -> Option<Language> {
    let Some(primary) = lang.primary() else {
        return Some(Language::EnglishUS);
    };
    let region = lang.region();
    let language = match primary {
        "en" => match region {
            Some("gb" | "au" | "nz" | "ie" | "za" | "in") => Language::EnglishGB,
            _ => Language::EnglishUS,
        },
        "de" | "gsw" => match region {
            Some("ch" | "li") => Language::GermanSwiss,
            _ => Language::German1996,
        },
        "el" => Language::GreekMono,
        "sr" if lang.script() != Some("latn") => Language::SerbianCyrillic,
        "mn" => Language::Mongolian,
        "no" => Language::NorwegianBokmal,
        _ => {
            return lang
                .tag()
                .and_then(Language::try_from_code)
                .or_else(|| Language::try_from_code(primary));
        }
    };
    Some(language)
}

/// The byte indices in `text` where a line may break although there is no space in front, by the
/// line breaking algorithm of Unicode (UAX #14): between the ideographs of Chinese and Japanese
/// (but not in front of their closing punctuation), after hyphens and dashes, and so on.
///
/// Breaks after spaces are not included; they are break points of their own that stretch for
/// justification. Neither are mandatory breaks, which are handled by the `white-space` processing.
///
/// `rules` are the `word-break` and the `line-break` of the text: `break-all` adds breaks between all
/// letters, and `keep-all` removes the ones between Chinese, Japanese and Korean characters.
///
/// If the `context` has a run in front of the text, 0 is a break opportunity if there is one between
/// the two.
///
/// With `anywhere` these rules are not used: the text can be broken between all characters.
fn break_opportunities_between_letters(
    text: &str,
    rules: BreakRules,
    context: BreakContext,
    anywhere: Option<Anywhere>,
) -> std::iter::Peekable<std::vec::IntoIter<usize>> {
    let mut breaks: Vec<usize> = Vec::new();
    if let Some(rule) = anywhere {
        breaks.extend(rule.at_start.then_some(0));
        breaks.extend(text.grapheme_indices(true).map(|(index, _)| index).filter(|&index| {
            let (before, after) = (text[..index].chars().next_back(), text[index..].chars().next());
            before.zip(after).is_some_and(|(before, after)| breaks_anywhere_between(before, after, rule.break_spaces))
        }));
        return breaks.into_iter().peekable();
    }
    let [before_last, last] = context.before;
    let at_start = context.boundary.zip(last).zip(text.chars().next()).is_some_and(|((rules, before), after)| {
        rules.breaks_between(before, after)
            || rules.breaks_at_quotation_mark(last.into_iter().chain(before_last), text.chars().chain(context.after))
    });
    breaks.extend(at_start.then_some(0));
    breaks.extend(rules.segmenter().segment_str(text).filter(|&index| {
        index > 0 && index < text.len() && !text[..index].ends_with(is_breakable_space) && !rules.forbid(text, index)
    }));
    let ruled = breaks.len();
    for (index, mark) in text.char_indices().filter(|&(_, ch)| !ch.is_ascii()) {
        // in front of an opening mark, and behind a closing one
        let index = match mark.general_category() {
            GeneralCategory::InitialPunctuation => index,
            GeneralCategory::FinalPunctuation => index + mark.len_utf8(),
            _ => continue,
        };
        let before = text[..index].chars().rev().chain(last);
        let after = text[index..].chars().chain(context.after);
        if index > 0 && index < text.len() && rules.breaks_at_quotation_mark(before, after) {
            breaks.push(index);
        }
    }
    if breaks.len() > ruled {
        breaks.sort_unstable();
        breaks.dedup();
    }
    breaks.into_iter().peekable()
}

/// What is around a text run whose breaks are looked for.
#[derive(Debug, Clone, Copy, Default)]
struct BreakContext {
    /// The last two characters of the text run in front, if it follows that one directly (with no
    /// inline box in between).
    before: [Option<char>; 2],
    /// The first character of the text run that follows directly.
    after: Option<char>,
    /// The rules for the break between the text and the run in front of it: without them there is
    /// none.
    boundary: Option<BreakRules>,
}

/// The breaks of a text with `line-break: anywhere`.
#[derive(Clone, Copy)]
struct Anywhere {
    /// Whether a line may break in front of a space too (`white-space: break-spaces`).
    break_spaces: bool,
    /// Whether a line may break between the text and the one in front of it.
    at_start: bool,
}

/// Whether a line may break between two characters with `line-break: anywhere`. Not next to a
/// space or a new line, which have breaks of their own (but in front of a space of `break-spaces`),
/// and an invisible character stays with the one in front of it.
fn breaks_anywhere_between(before: char, after: char, break_spaces: bool) -> bool {
    let is_gap = |ch: char| is_breakable_space(ch) || ch == '\n';
    !is_gap(before) && (!is_gap(after) || break_spaces && after != '\n') && !is_invisible_formatting(after)
}

/// What decides where the text of a run can be broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BreakRules {
    word_break: WordBreak,
    strictness: Strictness,
    /// Whether the writing system is Chinese or Japanese, which has breaks of its own.
    chinese_or_japanese: bool,
}

/// `line-break`, from the most breaks to the least.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Strictness {
    Loose,
    Normal,
    Strict,
}

impl From<WordBreak> for BreakRules {
    fn from(word_break: WordBreak) -> Self {
        BreakRules { word_break, strictness: Strictness::Strict, chinese_or_japanese: false }
    }
}

impl BreakRules {
    fn of(style: Option<&ComputedValues>) -> Self {
        let Some(style) = style else { return WordBreak::Normal.into() };
        BreakRules {
            word_break: style.text.word_break,
            strictness: match style.text.line_break {
                LineBreakRules::Auto | LineBreakRules::Strict => Strictness::Strict,
                LineBreakRules::Normal => Strictness::Normal,
                // (next to text with `anywhere` the other text decides)
                LineBreakRules::Loose | LineBreakRules::Anywhere => Strictness::Loose,
            },
            chinese_or_japanese: style.font.lang.is_chinese_or_japanese(),
        }
    }

    /// The rules for the break between two text runs: `break-all` if either has it, `keep-all`
    /// only if both have it, and the stricter `line-break`.
    fn between(self, after: BreakRules) -> BreakRules {
        BreakRules {
            word_break: match (self.word_break, after.word_break) {
                (WordBreak::BreakAll, _) | (_, WordBreak::BreakAll) => WordBreak::BreakAll,
                (WordBreak::KeepAll, WordBreak::KeepAll) => WordBreak::KeepAll,
                _ => WordBreak::Normal,
            },
            strictness: self.strictness.max(after.strictness),
            chinese_or_japanese: self.chinese_or_japanese && after.chinese_or_japanese,
        }
    }

    fn segmenter(self) -> icu_segmenter::LineSegmenterBorrowed<'static> {
        use icu_segmenter::options::{LineBreakOptions, LineBreakStrictness, LineBreakWordOption};
        use icu_segmenter::{LineSegmenter, LineSegmenterBorrowed};
        static SEGMENTERS: [std::sync::OnceLock<LineSegmenterBorrowed<'static>>; 12] =
            [const { std::sync::OnceLock::new() }; 12];
        // (not the `keep-all` of the segmenter: it also keeps a hyphen from breaking, which
        // `keep-all` leaves alone, so the breaks between letters are taken out of the normal ones)
        let break_all = self.word_break == WordBreak::BreakAll;
        let number = self.strictness as usize * 4 + usize::from(self.chinese_or_japanese) * 2 + usize::from(break_all);
        *SEGMENTERS[number].get_or_init(|| {
            let japanese = icu_locale_core::langid!("ja");
            let mut options = LineBreakOptions::default();
            options.word_option = Some(if break_all { LineBreakWordOption::BreakAll } else { LineBreakWordOption::Normal });
            options.strictness = Some(match self.strictness {
                Strictness::Loose => LineBreakStrictness::Loose,
                Strictness::Normal => LineBreakStrictness::Normal,
                Strictness::Strict => LineBreakStrictness::Strict,
            });
            // (Chinese has the same rules)
            options.content_locale = self.chinese_or_japanese.then_some(&japanese);
            LineSegmenter::new_auto(options)
        })
    }

    /// Whether a line may break between two characters, apart from the breaks at spaces.
    fn breaks_between(self, before: char, after: char) -> bool {
        let (pair, index): (String, usize) = ([before, after].into_iter().collect(), before.len_utf8());
        !is_breakable_space(before)
            && !is_breakable_space(after)
            && !self.forbid(&pair, index)
            && self.segmenter().segment_str(&pair).any(|at| at == index)
    }

    /// Whether a line may break in front of an opening quotation mark or behind a closing one,
    /// because the characters on both sides of the mark are East Asian: the mark is a bracket then
    /// (rules LB19 and LB19a of UAX #14 since Unicode 16; the segmenter has the rules of 15.1, which
    /// keep all quotation marks with the text on both sides). `before` goes backwards.
    fn breaks_at_quotation_mark(
        self,
        mut before: impl Iterator<Item = char>,
        mut after: impl Iterator<Item = char>,
    ) -> bool {
        let (Some(last), Some(next)) = (before.next(), after.next()) else { return false };
        const IDEOGRAPH: char = '字';
        let east_asian = |ch: Option<char>| ch.is_some_and(segment_break::is_east_asian);
        if next.general_category() == GeneralCategory::InitialPunctuation {
            east_asian(Some(last)) && east_asian(after.next()) && self.breaks_between(last, IDEOGRAPH)
        } else if last.general_category() == GeneralCategory::FinalPunctuation {
            east_asian(before.next()) && east_asian(Some(next)) && self.breaks_between(IDEOGRAPH, next)
        } else {
            false
        }
    }

    /// Whether the rules forbid a break that the segmenter allows.
    fn forbid(self, text: &str, index: usize) -> bool {
        match self.word_break {
            WordBreak::KeepAll if is_between_cjk_letters(text, index) => true,
            WordBreak::BreakAll => false,
            // (the segmenter allows these breaks with `normal`, but the specification only with
            // `loose`)
            _ => self.strictness == Strictness::Normal && text[index..].starts_with(is_conditional_kana),
        }
    }
}

/// Small kana and the prolonged sound mark: the class CJ of UAX #14.
fn is_conditional_kana(ch: char) -> bool {
    matches!(ch,
        '\u{3041}' | '\u{3043}' | '\u{3045}' | '\u{3047}' | '\u{3049}' | '\u{3063}' | '\u{3083}'
        | '\u{3085}' | '\u{3087}' | '\u{308E}' | '\u{3095}'..='\u{3096}' | '\u{30A1}' | '\u{30A3}'
        | '\u{30A5}' | '\u{30A7}' | '\u{30A9}' | '\u{30C3}' | '\u{30E3}' | '\u{30E5}' | '\u{30E7}'
        | '\u{30EE}' | '\u{30F5}'..='\u{30F6}' | '\u{30FC}' | '\u{31F0}'..='\u{31FF}'
        | '\u{FF67}'..='\u{FF70}' | '\u{1B132}' | '\u{1B150}'..='\u{1B152}' | '\u{1B155}'
        | '\u{1B164}'..='\u{1B167}')
}

/// Whether the characters on both sides of `index` are letters of Chinese, Japanese or Korean:
/// `word-break: keep-all` sets them like the letters of a Latin word.
fn is_between_cjk_letters(text: &str, index: usize) -> bool {
    let letter = |ch: char| ch.is_alphabetic() && is_cjk(ch);
    text[..index].chars().next_back().is_some_and(letter) && text[index..].chars().next().is_some_and(letter)
}

/// Whether a line may break after a white space character, as a space that stretches when the
/// line is justified. The no-break spaces (U+00A0, U+2007 FIGURE SPACE and U+202F NARROW NO-BREAK
/// SPACE, class GL of UAX #14) are white space for Unicode and `char::is_whitespace`, but glue the
/// words on both sides together.
/// They stretch in justified text all the same, as [`Tie`]s.
fn is_breakable_space(ch: char) -> bool {
    ch.is_whitespace() && !is_no_break_space(ch)
}

/// Whether a character is removed at the end of a line where white space collapses. The other
/// space separators (like U+3000 IDEOGRAPHIC SPACE) hang there instead.
fn is_removed_at_line_end(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{1680}')
}

/// Whether a line does not break between a character and an inline-level box next to it: the
/// characters of the classes GL, WJ and ZWJ of UAX #14, but for U+00A0 NO-BREAK SPACE, next to
/// which a line breaks for compatibility (CSS Text 3, 5.1).
fn glues_to_boxes(ch: char) -> bool {
    matches!(
        ch,
        '\u{34f}' | '\u{35c}'..='\u{362}' | '\u{f08}' | '\u{f0c}' | '\u{f12}' | '\u{180e}' | '\u{200d}'
            | '\u{2007}' | '\u{2011}' | '\u{202f}' | '\u{2060}' | '\u{feff}'
    )
}

fn is_no_break_space(ch: char) -> bool {
    matches!(ch, '\u{a0}' | '\u{2007}' | '\u{202f}')
}

/// Whether a justified line is stretched at the break opportunity at `index` of `text`: when
/// the character before or after it is a Chinese, Japanese or Korean character (or full-width
/// punctuation), which are set without spaces.
fn is_justified_between(text: &str, index: usize) -> bool {
    let before = text[..index].chars().next_back();
    let after = text[index..].chars().next();
    [before, after].into_iter().flatten().any(is_cjk)
}

fn is_cjk(ch: char) -> bool {
    use unicode_script::{Script, UnicodeScript};
    matches!(
        ch.script(),
        Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul | Script::Bopomofo
    ) || matches!(ch, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

/// The words of `text`: the byte ranges `(start, end)` of its runs of letters.
fn word_ranges(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut characters = text.char_indices();
    std::iter::from_fn(move || {
        let (start, _) = characters.by_ref().find(|(_, character)| character.is_alphabetic())?;
        let end = characters
            .by_ref()
            .find(|(_, character)| !character.is_alphabetic())
            .map_or(text.len(), |(index, _)| index);
        Some((start, end))
    })
}

/// Creates the paragraphs that draw the markers of list items. Runs after the line boxes are
/// created, because the marker is aligned with the first line of the item.
pub struct ListMarkerCreator;

impl<'a> System<'a> for ListMarkerCreator {
    type SystemData = (
        Entities<'a>,
        (Read<'a, components::TextList>, Read<'a, components::ExtraPaintFlow>),
        ReadStorage<'a, InlineFormattingContext>,
        ReadStorage<'a, components::ListMarker>,
        ReadStorage<'a, components::Decoration>,
        WriteStorage<'a, components::Position>,
        WriteStorage<'a, Paragraph>,
        Write<'a, components::PaintParagraphs>,
        Write<'a, components::PaintGraphics>,
        WriteStorage<'a, components::VectorGraphics>,
        Read<'a, FontMap>,
        Read<'a, StructureTree>,
    );

    fn run(
        &mut self,
        (entities, (text_list, extra_flow), ifcs, markers, decorations, mut positions, mut paragraphs, mut paint_paragraphs, mut paint_graphics, mut graphics, font_map, structure): Self::SystemData,
    ) {
        use components::BlockLevelElement;
        // The markers whose item has not yet produced its first line, in every flow: the one of the pages, the ones of the
        // boxes that are placed separately, and the ones of the rows of tables that are repeated. (The lines of a box
        // that is placed separately are not those of an item around it.)
        type InFlow = (Option<usize>, Option<usize>);
        let mut pending: HashMap<InFlow, Vec<Entity>> = HashMap::new();
        let mut created = vec![];
        let baselines: HashMap<Entity, (Px, Flow)> = ifcs
            .join()
            .flat_map(|ifc| ifc.lines.iter().map(|line| (line.entity, (line.baseline, ifc.flow))))
            .collect();
        // the edge of an item that its marker is at: the one of its border where the lines start
        let item_edge = |item: Entity, marker: &components::ListMarker, flow: Flow, content: components::Position| {
            let decoration = decorations.get(item).copied().unwrap_or_default();
            let (border, padding) = (decoration.border, decoration.padding);
            match (flow.is_vertical(), marker.rtl) {
                (false, false) => content.x - padding.left - border.left,
                (false, true) => content.x + content.width + padding.right + border.right,
                (true, false) => content.y - padding.top - border.top,
                (true, true) => content.y + content.height + padding.bottom + border.bottom,
            }
        };
        let flow = text_list.list.iter().map(|&element| ((None, None), element));
        let others = extra_flow.0.iter().map(|event| ((event.group, event.repeated), event.element));
        for (in_flow, elem) in flow.chain(others) {
            match elem {
                BlockLevelElement::ContainerStart(item) => {
                    let Some(marker) = markers.get(item) else { continue };
                    let pending = pending.entry(in_flow).or_default();
                    pending.push(item);
                    let (Some(flow), Some(&item_box)) = (marker.alone, positions.get(item)) else { continue };
                    // the item has no line: its marker is on one at the top of it (and so are the ones of the items around it)
                    let height = marker.line.0 + marker.line.1;
                    let mut line = components::Position { z: components::ZIndex(item_box.z.0 + 1), ..item_box };
                    match flow {
                        Flow::HorizontalTb => line.height = height,
                        Flow::VerticalRl => (line.x, line.width) = (item_box.x + item_box.width - height, height),
                        Flow::VerticalLr => line.width = height,
                    }
                    for outer in pending.drain(..) {
                        let (around, outer_box) = (markers.get(outer).unwrap(), positions.get(outer).copied().unwrap_or(item_box));
                        created.push((outer, item, item_edge(outer, around, flow, outer_box), line, marker.line.0, flow, around.clone()));
                    }
                }
                BlockLevelElement::Leaf(leaf) => {
                    let Some(pending) = pending.get_mut(&in_flow).filter(|pending| !pending.is_empty()) else {
                        continue;
                    };
                    // the leaves of inline content are the line boxes
                    let Some(&(baseline, flow)) = baselines.get(&leaf) else { continue };
                    let line_pos = *positions.get(leaf).unwrap();
                    for item in pending.drain(..) {
                        let marker = markers.get(item).unwrap();
                        let item_box = positions.get(item).copied().unwrap_or(line_pos);
                        created.push((item, leaf, item_edge(item, marker, flow, item_box), line_pos, baseline, flow, marker.clone()));
                    }
                }
                _ => {}
            }
        }

        for (item, line, item_edge, line_pos, baseline, flow, marker) in created {
            let size = marker.face.font_size;
            let (line_x, line_y) = flow.line_origin((line_pos.x, line_pos.y, line_pos.width, line_pos.height), baseline);
            // These shapes are not available in most fonts, so they are drawn instead.
            let shape = match marker.text.as_str() {
                "\u{25E6}" => Some((size * 0.36, false)),
                "\u{25AA}" => Some((size * 0.3, true)),
                _ => None,
            };
            if let Some((diameter, filled)) = shape {
                let distance = size * 0.4 + diameter / 2.0;
                let along = if marker.rtl { item_edge + distance } else { item_edge - distance };
                let above = size * 0.3;
                let (center_x, center_y) = if flow.is_vertical() { (line_x + above, along) } else { (along, line_y - above) };
                let mut ops = vec![];
                if filled {
                    // a horizontal line as thick as it is wide
                    ops.push(GraphicsOp::Line {
                        from_x: center_x - diameter / 2.0,
                        from_y: center_y,
                        to_x: center_x + diameter / 2.0,
                        to_y: center_y,
                        thickness: diameter,
                    });
                } else {
                    let stroke = size * 0.06;
                    let radius = (diameter - stroke) / 2.0;
                    const SEGMENTS: usize = 24;
                    let point = |i: usize| {
                        let angle = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
                        (
                            center_x + radius * angle.cos(),
                            center_y + radius * angle.sin(),
                        )
                    };
                    for i in 0..SEGMENTS {
                        let (from_x, from_y) = point(i);
                        let (to_x, to_y) = point(i + 1);
                        ops.push(GraphicsOp::Line {
                            from_x,
                            from_y,
                            to_x,
                            to_y,
                            thickness: stroke,
                        });
                    }
                }
                let entity = entities
                    .build_entity()
                    .with(
                        components::Position {
                            y: line_pos.y,
                            height: Px(0.0),
                            ..line_pos
                        },
                        &mut positions,
                    )
                    .with(
                        components::VectorGraphics {
                            ops,
                            color: Some(marker.face.color),
                        },
                        &mut graphics,
                    )
                    .build();
                paint_graphics.0.push(components::PaintGraphic { entity, owner: item, line });
                continue;
            }
            let font = &font_map[&marker.face.font_name];
            let gap = if marker.explicit { Px(0.0) } else { marker.face.font_size * 0.4 };
            let start_of = |width: Px| if marker.rtl { item_edge + gap } else { item_edge - gap - width };
            // (the characters that stand upright in a vertical line are drawn at their places on the page)
            let shape = |start_y: Px| {
                let vertical = flow.is_vertical().then_some(VerticalPiece { flow, baseline_x: line_x, start_y });
                shape_line_in_flow(&marker.text, font, &marker.face, marker.rtl, vertical)
            };
            let mut shaped = shape(Px(0.0));
            let start = start_of(shaped.width);
            if flow.is_vertical() {
                shaped = shape(start);
                let [a, b, c, d] = flow.text_matrix();
                shaped.ops.insert(0, TextOperator::SetTransform(components::TransformMatrix { a, b, c, d, e: line_x, f: start }));
            }
            let ShapedLine { mut ops, color_glyphs, .. } = shaped;
            // the marker is the label (`Lbl`) of the list item
            if let Some(tag) = structure.content_tag(item, 0) {
                ops.insert(0, TextOperator::BeginTag(tag));
                ops.push(TextOperator::EndMarkedContent);
            }
            let start_pos = if flow.is_vertical() { (line_x, start) } else { (start, line_y) };
            let color_glyphs = color_glyphs
                .into_iter()
                .map(|glyph| {
                    // (they stand upright in a vertical line)
                    let (x, baseline) = if flow.is_vertical() {
                        (line_x + size * (IDEOGRAPHIC_CENTER - 0.5), start + glyph.x + size * (IDEOGRAPHIC_CENTER + 0.5))
                    } else {
                        (glyph.x + start, glyph.baseline + line_y)
                    };
                    PlacedColorGlyph { x, baseline, ..glyph }
                })
                .collect();
            let paragraph = entities
                .build_entity()
                .with(
                    components::Position {
                        y: line_pos.y,
                        height: Px(0.0),
                        ..line_pos
                    },
                    &mut positions,
                )
                .with(
                    Paragraph {
                        start_pos,
                        ops,
                        color_glyphs,
                    },
                    &mut paragraphs,
                )
                .build();
            paint_paragraphs.0.push(components::PaintParagraph { paragraph, owner: item, first_line: line, marker: true });
        }
    }
}

/// Moves the contents of `inline-block` boxes to the place of the box on its line.
///
/// The contents of a box are laid out relative to the margin box of the box, see
/// [`components::AbsoluteGroup::owner`]. This runs after pagination because the line the box is
/// on can be on any page, and before the line boxes are created, because everything that is
/// drawn is derived from the final positions.
/// The ascent and descent of the box of an inline-level entity: a piece of text or an atomic box.
fn own_extent(
    entity: Entity,
    text_runs: &ReadStorage<components::TextRun>,
    intrinsic_sizes: &impl GenericReadStorage<Component = components::IntrinsicSize>,
) -> Option<(Px, Px)> {
    if let Some(run) = text_runs.get(entity) {
        return Some((run.baseline, run.line_height - run.baseline));
    }
    match intrinsic_sizes.get(entity) {
        Some(&IntrinsicSize::SizeWithBaseline { height, baseline, .. }) => {
            Some((baseline, height - baseline))
        }
        _ => None,
    }
}

/// How far the box of `entity` is raised above the baseline of its line (which is
/// `line_baseline` from the top of a line of `line_height`) by its `vertical-align`.
fn align_raise(
    entity: Entity,
    own: (Px, Px),
    aligns: &ReadStorage<components::VerticalAlignment>,
    line_baseline: Px,
    line_height: Px,
) -> Px {
    let Some(align) = aligns.get(entity) else {
        return Px(0.0);
    };
    match align.place(own) {
        components::LinePlacement::Raise(raise) => raise,
        components::LinePlacement::Top { inner, ascent, .. } => line_baseline - ascent + inner,
        components::LinePlacement::Bottom { inner, descent, .. } => {
            descent - (line_height - line_baseline) + inner
        }
    }
}

pub struct PlaceInlineBlocks;

impl<'a> System<'a> for PlaceInlineBlocks {
    type SystemData = (
        Read<'a, components::AbsoluteGroups>,
        ReadStorage<'a, InlineFormattingContext>,
        ReadStorage<'a, IntrinsicSize>,
        ReadStorage<'a, components::RelativeOffset>,
        ReadStorage<'a, components::VerticalAlignment>,
        WriteStorage<'a, Position>,
        Write<'a, super::fragments::InlinePlacements>,
        Read<'a, BreakPointStore>,
    );

    fn run(
        &mut self,
        (groups, ifcs, intrinsic_sizes, relative_offsets, aligns, mut positions, mut anchors, break_points): Self::SystemData,
    ) {
        // where the margin box of every box is, as (x, y, page)
        let mut placements: HashMap<Entity, (Px, Px, usize, Entity)> = HashMap::new();

        for ifc in ifcs.join() {
            if ifc.atom_offsets.is_empty() {
                continue;
            }
            let ifc = ifc.view(&break_points);
            for (line_num, line) in ifc.lines.iter().enumerate() {
                let line_pos = match positions.get(line.entity) {
                    Some(&pos) => pos,
                    None => continue,
                };
                let from = ifc.break_points[line.from_break];
                let to = ifc.break_points[line.to_break];

                // The top left corner of the margin box of a box that is `along` the line from
                // its start and whose baseline is at `baseline` of its `height`. In a vertical
                // flow the line runs down and the block start edge of the line is on the
                // right, so the box hangs from there.
                let flow = ifc.flow;
                let line_size = flow.swap((line_pos.width, line_pos.height)).0;
                // `position: relative` moves the box after it is placed
                let shift = |atom: Entity| {
                    let (mut dx, mut dy) = relative_offsets
                        .get(atom)
                        .map_or((Px(0.0), Px(0.0)), |offset| {
                            offset.resolve_in_line(flow, line_size, ifc.base_rtl)
                        });
                    // `vertical-align`
                    if let Some(&IntrinsicSize::SizeWithBaseline { height, baseline, .. }) =
                        intrinsic_sizes.get(atom)
                    {
                        let raise = align_raise(
                            atom,
                            (baseline, height - baseline),
                            &aligns,
                            line.baseline,
                            line.height,
                        );
                        if flow.is_vertical() {
                            dx += raise;
                        } else {
                            dy = dy - raise;
                        }
                    }
                    (dx, dy)
                };
                let place = |along: Px, baseline: Px, height: Px| {
                    if flow.is_vertical() {
                        let right = line_pos.x + line_pos.width;
                        (right - (line.baseline - baseline) - height, line_pos.y + along)
                    } else {
                        (line_pos.x + along, line_pos.y + line.baseline - baseline)
                    }
                };

                if !ifc.bidi_runs.is_empty() {
                    // the boxes are reordered with the text
                    for (atom, offset) in ifc.visual_atom_offsets(line_num, line_size) {
                        let Some(&IntrinsicSize::SizeWithBaseline { baseline, height, .. }) =
                            intrinsic_sizes.get(atom)
                        else {
                            continue;
                        };
                        if !ifc.atom_offsets.iter().any(|&(entity, _)| entity == atom) {
                            continue;
                        }
                        let (x, y) = place(offset, baseline, height);
                        let (dx, dy) = shift(atom);
                        placements.insert(atom, (x + dx, y + dy, line_pos.page, line.entity));
                    }
                    continue;
                }

                // the same word spacing as the line box creator uses
                let word_spacing = ifc.word_spacing(line_num, line_size);

                let last_tab = ifc.last_tab(line.from_break, line.to_break);
                let start_spacing = ifc.edge_spacing(line.from_break, line.to_break).0;

                for (&(atom, offset), &element) in ifc.atom_offsets.iter().zip(&ifc.atom_elements) {
                    let (width, baseline, height) = match intrinsic_sizes.get(atom) {
                        Some(&IntrinsicSize::SizeWithBaseline {
                            width, baseline, height,
                        }) => (width, baseline, height),
                        _ => continue,
                    };
                    if width == Px::ZERO {
                        // A box without width is on no line by its position (it is where the
                        // line ends as well as where it starts): the line is the one that has it.
                        let on_line = ifc.element_span(from, to).is_some_and(|(start, end)| {
                            ifc.elements
                                .iter()
                                .position(|&element| element == atom)
                                .is_some_and(|index| (start..=end).contains(&index))
                        });
                        if !on_line {
                            continue;
                        }
                    } else if offset < from.advance_after
                        || offset >= to.advance_before
                    {
                        continue;
                    }
                    // the gaps that justification stretches in front of the box
                    let spaces = ifc.break_points[line.from_break + 1..line.to_break]
                        .iter()
                        .filter(|point| {
                            InlineView::stretches(point, last_tab) && point.advance_before < offset
                        })
                        .count()
                        + ifc.stretched_ties(from.advance_after, offset - Px::from_subpixels(1), last_tab).len();
                    let tabs = ifc
                        .tab_widths(line.from_break, line.to_break, line.indent)
                        .filter(|(tab, _, _)| tab.element < element)
                        .fold(Px(0.0), |total, (_, width, _)| total + width);
                    // (a box in front of the first character is not moved)
                    let trimmed = if start_spacing != Px(0.0) && ifc.edge_spacings[line.from_break].start_place.0 < element as usize {
                        start_spacing
                    } else {
                        Px(0.0)
                    };
                    let along = ifc.line_start_offset(line_num, line_size, word_spacing)
                        + (offset - from.advance_after)
                        - trimmed
                        + tabs
                        + word_spacing.before(spaces);
                    let (x, y) = place(along, baseline, height);
                    let (dx, dy) = shift(atom);
                    placements.insert(atom, (x + dx, y + dy, line_pos.page, line.entity));
                }
            }
        }

        // The contents of a box that is inside of another box move with that box, so the outer
        // boxes are placed first.
        let depth = |mut group: usize| {
            let mut depth = 0;
            while let Some(parent) = groups.groups[group].parent {
                group = parent;
                depth += 1;
            }
            depth
        };
        let mut order: Vec<usize> = (0..groups.groups.len())
            .filter(|&g| {
                groups.groups[g]
                    .owner
                    .map_or(false, |owner| placements.contains_key(&owner))
            })
            .collect();
        order.sort_by_key(|&g| depth(g));

        for group in order {
            let owner = groups.groups[group].owner.unwrap();
            let (dx, dy, page, line) = placements[&owner];
            anchors.0.push((owner, line));
            // the entities of the box, and of the absolutely positioned boxes in it (those
            // have no owner: their containing block is the box or a box in it)
            let mut moving = vec![group];
            let mut next = 0;
            while let Some(&current) = moving.get(next) {
                next += 1;
                for &entity in &groups.groups[current].entities {
                    if let Some(pos) = positions.get_mut(entity) {
                        pos.x += dx;
                        pos.y += dy;
                        pos.page = page;
                    }
                }
                for (child, other) in groups.groups.iter().enumerate() {
                    if other.parent != Some(current) || child == current {
                        continue;
                    }
                    match other.owner {
                        // (a group that is anchored to a box is placed with that box)
                        None if other.anchor.is_some() => {}
                        None => moving.push(child),
                        Some(owner) => {
                            // an inline-block box in the box moves with it
                            if let Some(placement) = placements.get_mut(&owner) {
                                placement.0 += dx;
                                placement.1 += dy;
                                placement.2 = page;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LineLink<'a> {
    Href(&'a str),
    Footnote { body: Entity, call: &'a str },
}

pub struct LineBoxCreator;

impl<'a> System<'a> for LineBoxCreator {
    type SystemData = (
        Entities<'a>,
        WriteStorage<'a, InlineFormattingContext>,
        ReadStorage<'a, components::TextRun>,
        ReadStorage<'a, components::IntrinsicSize>,
        ReadStorage<'a, ComputedValues>,
        ReadStorage<'a, components::RelativeOffset>,
        ReadStorage<'a, components::VerticalAlignment>,
        Read<'a, EntityHrefs>,
        ReadStorage<'a, components::FootnoteCall>,
        Write<'a, Hyperlinks>,
        WriteStorage<'a, super::anchors::InlineAnchor>,
        WriteStorage<'a, components::Position>,
        WriteStorage<'a, Paragraph>,
        Write<'a, components::PaintParagraphs>,
        Write<'a, components::PaintGraphics>,
        (Write<'a, super::fragments::InlinePlacements>, Write<'a, LineOverflow>),
        WriteStorage<'a, components::VectorGraphics>,
        Read<'a, FontMap>,
        Read<'a, StructureTree>,
        ReadStorage<'a, components::Decoration>,
        Read<'a, super::text::GlyphStore>,
        Write<'a, BreakPointStore>,
        WriteStorage<'a, components::MathFragment>,
    );

    fn run(
        &mut self,
        (
            entities,
            inline_formatting_contexts,
            text_runs,
            intrinsic_sizes,
            computed_values,
            relative_offsets,
            aligns,
            entity_hrefs,
            footnote_calls,
            mut hyperlinks,
            mut inline_anchors,
            mut positions,
            mut paragraphs,
            mut paint_paragraphs,
            mut paint_graphics,
            (mut inline_placements, mut line_overflow),
            mut graphics,
            font_map,
            structure,
            decorations,
            glyph_store,
            mut break_store,
            mut math_fragments,
        ): Self::SystemData,
    ) {
        let footnotes: HashMap<_, _> = (&entities, &footnote_calls)
            .join()
            .map(|(body, call)| (call.0, body))
            .collect();
        // the operators of the strings of leaders, which are shaped to be measured
        let mut measuring = TextOps::default();
        // the pieces of a line, and the order in which they are drawn, for the next line
        let mut pieces: Vec<LinePiece> = Vec::new();
        let mut order: Vec<usize> = Vec::new();
        for (context, ifc) in (&entities, &inline_formatting_contexts).join() {
            let ifc = ifc.view(&break_store);
            let break_points = ifc.break_points;
            let InlineFormattingContext { lines, elements, .. } = &*ifc;
            if elements.is_empty() {
                // an empty block has nothing to draw, but other contexts still do
                continue;
            }

            let mut ops = TextOps::default();
            let mut color_glyphs: Vec<components::PlacedColorGlyph> = vec![];
            let mut previous_font: Option<(crate::layout::text::font::FontName, Px)> = None;
            let mut previous_color: Option<PaintColor> = None;
            let mut paragraph_pos: Option<components::Position> = None;
            let mut paragraph_first_line: Option<Entity> = None;

            // position of the first baseline of the paragraph
            let mut paragraph_start = (Px(0.0), Px(0.0));

            // The x-intervals on the current line of the hyperlinks that have text on it, as
            // `(target, link node, start, end, shift down)`. Adjacent intervals of the same link are merged as
            // the pieces of the line are visited from left to right.
            let mut link_intervals: Vec<(LineLink<'_>, Option<StructNodeId>, Px, Px, Px)> = Vec::new();

            // The tag of the open marked-content sequence and the end of the text it covers so
            // far. Consecutive pieces of the same text node share a sequence as long as they
            // are in logical order; it ends at page breaks because every page has its own
            // content stream.
            let mut open_tag: Option<(ContentTag, usize)> = None;

            for (line_num, line) in lines.iter().enumerate() {
                let to = line.to_break;

                let line_pos = *positions
                    .get(line.entity)
                    .expect("every line should have been assigned a position by now");

                if line_num == 0 {
                    paragraph_start = (line_pos.x, line_pos.y + line.baseline);
                }

                // In a vertical flow the lines run downwards: the size of a line along the line is
                // its physical height.
                let flow = ifc.flow;
                let line_size = flow.swap((line_pos.width, line_pos.height)).0;
                // The physical place of the start of the line on the baseline, which is where
                // the line matrix of vertical text goes.
                let line_origin = flow.line_origin(
                    (line_pos.x, line_pos.y, line_pos.width, line_pos.height),
                    line.baseline,
                );

                // if we want to justify the text we have to add word-spacing
                let word_spacing = ifc.word_spacing(line_num, line_size);

                // Check if a page break happened between this line and the previous. If a page
                // break happend we have to add the existing (partial) paragraph to the previous
                // page and create a fresh paragraph for the remaining lines.
                if paragraph_pos.map(|pos| pos.page) != Some(line_pos.page) {
                    if open_tag.take().is_some() {
                        ops.push(TextOperator::EndMarkedContent);
                    }
                    if let Some(pos) = paragraph_pos {
                        let paragraph = entities
                            .build_entity()
                            .with(pos, &mut positions)
                            .with(
                                Paragraph {
                                    start_pos: paragraph_start,
                                    ops: std::mem::take(&mut ops),
                                    color_glyphs: std::mem::take(&mut color_glyphs),
                                },
                                &mut paragraphs,
                            )
                            .build();
                        paint_paragraphs.0.push(components::PaintParagraph {
                            paragraph, owner: context, first_line: paragraph_first_line.expect("paragraph has a first line"), marker: false,
                        });
                    }
                    paragraph_first_line = Some(line.entity);
                    ops.clear();
                    // room for the text of the lines of the paragraph on this page
                    let lines_here = lines[line_num..]
                        .iter()
                        .take_while(|later| positions.get(later.entity).is_some_and(|pos| pos.page == line_pos.page))
                        .count()
                        .max(1);
                    let last_here = &lines[line_num + lines_here - 1];
                    let (bytes, elements_here) = ifc.text_extent(line.from_break, last_here.to_break, &text_runs);
                    ops.reserve_for_text(bytes, lines_here + elements_here);
                    paragraph_start = (line_pos.x, line_pos.y + line.baseline);
                    if let Some(previous_font) = &previous_font {
                        ops.push(TextOperator::SetFont(
                            previous_font.0.clone(),
                            previous_font.1,
                        ))
                    }
                    if let Some(previous_color) = previous_color {
                        ops.push(TextOperator::SetColor(previous_color));
                    }
                    paragraph_pos = Some(components::Position {
                        y: line_pos.y,
                        height: Px(0.0),
                        ..line_pos
                    });
                }

                let to_break = break_points[to];
                ifc.line_pieces_with_anchors(line, &text_runs, |entity| inline_anchors.contains(entity), &mut pieces);
                let last_piece = pieces.iter().rposition(|piece| {
                    !piece.end_space
                        && (piece.start < piece.end
                            || !text_runs.contains(elements[piece.element])
                            || to_break.hyphen() && piece.element == to_break.element as usize)
                });

                if flow.is_vertical() {
                    // the text is turned: its x axis is the inline direction, which runs down
                    let [a, b, c, d] = flow.text_matrix();
                    ops.push(TextOperator::SetTransform(components::TransformMatrix {
                        a,
                        b,
                        c,
                        d,
                        e: line_origin.0,
                        f: line_origin.1,
                    }));
                }

                // the x position on the line and the x position of the text line matrix
                let mut advance = ifc.line_start_offset(line_num, line_size, word_spacing);
                if ifc.is_rtl_line(line) {
                    // (the spaces that hang behind the line are on its left)
                    advance -= to_break.end_space_outside();
                    if to_break.space() {
                        advance -= ifc.hanging_tabs(line.from_break, to, line.indent);
                    }
                }
                let last_tab = ifc.last_tab(line.from_break, to).map(|tab| (tab.element as usize, tab.char_index));
                let mut gaps_before = 0;
                let mut text_cursor = Px(0.0);
                if advance != Px(0.0) {
                    ops.push(TextOperator::NewLine {
                        x_offset: advance,
                        leading: Px(0.0),
                    });
                    text_cursor = advance;
                }
                let extent = ifc.line_extent(line);
                if extent > line_size {
                    // (it goes over the end of the line, which is on the left from right to left)
                    let start = if ifc.is_rtl_line(line) { line_size - extent } else { Px(0.0) };
                    let content = if flow.is_vertical() {
                        Rect { x: line_pos.x, y: line_pos.y + start, width: line_pos.width, height: extent }
                    } else {
                        Rect { x: line_pos.x + start, y: line_pos.y, width: extent, height: line_pos.height }
                    };
                    line_overflow.0.insert(line.entity, content);
                }

                super::bidi::visual_order_into(pieces.len(), |index| pieces[index].level, &mut order);
                super::bidi::place_edges(&mut order, &ifc.edge_places, |index| pieces[index].element);
                let edge_pieces = ifc.edge_pieces(line, &pieces, &order, &text_runs);
                let edge_spacing = ifc.visual_edge_spacing(line);
                for &piece_index in &order {
                    let piece = pieces[piece_index];
                    let entity = elements[piece.element];
                    // The x position of the current piece on the line, before its width is
                    // added to `advance`.
                    let piece_start = advance;
                    // the spaces that hang behind the line are not underlined, nor part of a link
                    let hangs_outside = piece.end_space && to_break.space();
                    // `position: relative` on an inline box moves the text in it, and the boxes
                    // that are atomic inlines (those are shifted when they are placed); the
                    // space that they take up on the line stays. (Not in vertical text: the text
                    // matrix is turned there.)
                    let (mut physical_x, mut physical_y) = relative_offsets
                        .get(entity)
                        .map_or((Px(0.0), Px(0.0)), |offset| {
                            offset.resolve_in_line(flow, line_size, ifc.base_rtl)
                        });
                    // `vertical-align` raises the box (to the right in vertical text, where the
                    // tops of the glyphs are)
                    // the part of a formula that is on more than one line
                    let formula_part = ifc.formula_part(piece.element, piece.start..piece.end);
                    if let Some(own) = formula_part
                        .map(|part| (part.baseline, part.height - part.baseline))
                        .or_else(|| own_extent(entity, &text_runs, &intrinsic_sizes))
                    {
                        let raise = align_raise(entity, own, &aligns, line.baseline, line.height);
                        if flow.is_vertical() {
                            physical_x += raise;
                        } else {
                            physical_y = physical_y - raise;
                        }
                    }
                    // the same move along the line and across it: along the line is to the
                    // right (down in vertical text) and across it is down (to the right)
                    let (shift_x, shift_y) = if flow.is_vertical() {
                        (physical_y, Px(0.0) - physical_x)
                    } else {
                        (physical_x, physical_y)
                    };
                    let shifted = shift_x != Px(0.0) || shift_y != Px(0.0);
                    // the move across the line, in physical terms
                    let cross_shift = if flow.is_vertical() { physical_x } else { physical_y };
                    if let Some(anchor) = inline_anchors.get_mut(entity) {
                        let offset = if flow.is_vertical() {
                            (physical_x, piece_start + physical_y)
                        } else {
                            (piece_start + physical_x, physical_y)
                        };
                        anchor.record(line.entity, piece.start, offset);
                    }
                    if piece.start == piece.end && text_runs.get(entity).is_some() && !(to_break.hyphen() && Some(piece_index) == last_piece) {
                        // An empty inline's strut can be an anchor but has no glyphs to paint.
                        continue;
                    }
                    // (a leader is an artifact: it is not the text of the document)
                    let tag = text_runs
                        .get(entity)
                        .filter(|run| run.leader.is_none())
                        .and_then(|_| structure.content_tag(entity, piece.start));
                    match (open_tag, tag) {
                        (Some((open, end)), Some(tag))
                            if open.slot == tag.slot && piece.start >= end =>
                        {
                            open_tag = Some((open, piece.end));
                        }
                        _ => {
                            if open_tag.take().is_some() {
                                ops.push(TextOperator::EndMarkedContent);
                            }
                            if let Some(tag) = tag {
                                ops.push(TextOperator::BeginTag(tag));
                                open_tag = Some((tag, piece.end));
                            }
                        }
                    }
                    let piece_width = if let Some((run, pattern)) =
                        text_runs.get(entity).and_then(|run| run.leader.clone().map(|pattern| (run, pattern)))
                    {
                        // A `leader()`: the string is repeated over what is left of the line, at
                        // the places of a grid that starts at the start of the line, so that the
                        // leaders of lines that follow each other line up.
                        let font = &font_map[&run.face.font_name];
                        let room = (line_size - ifc.line_extent(line)).max(Px(0.0));
                        let width = room / ifc.leaders_on(line.from_break, line.to_break).max(1) as f32;
                        if width > Px(0.0) && !flow.is_vertical() {
                            measuring.reset();
                            let unit = shape_piece_in_flow(
                                &pattern, font, &run.face.fallback, None, run.face.font_size, Px(0.0), &[], false, None, None, &mut measuring,
                            );
                            if unit > Px(0.0) {
                                let step = i64::from(unit.to_subpixels());
                                let first = (i64::from(advance.to_subpixels()).max(0) + step - 1) / step;
                                let last = i64::from((advance + width).to_subpixels()).div_euclid(step);
                                let count = (last - first).max(0) as usize;
                                if count > 0 {
                                    if previous_font != Some((run.face.font_name.clone(), run.face.font_size)) {
                                        ops.push(TextOperator::SetFont(run.face.font_name.clone(), run.face.font_size));
                                        previous_font = Some((run.face.font_name.clone(), run.face.font_size));
                                    }
                                    if previous_color != Some(run.face.color) {
                                        ops.push(TextOperator::SetColor(run.face.color));
                                        previous_color = Some(run.face.color);
                                    }
                                    let start = unit.scale_ratio(first as i32, 1);
                                    ops.push(TextOperator::BeginArtifact);
                                    ops.push(TextOperator::NewLine { x_offset: start - text_cursor, leading: Px(0.0) });
                                    text_cursor = start;
                                    shape_piece_in_flow(
                                        &pattern.repeat(count), font, &run.face.fallback, None, run.face.font_size, Px(0.0), &[], false, None, None, &mut ops,
                                    );
                                    ops.push(TextOperator::EndMarkedContent);
                                }
                            }
                        }
                        // the text that follows starts where the leader ends
                        ops.push(TextOperator::NewLine { x_offset: advance + width - text_cursor, leading: Px(0.0) });
                        text_cursor = advance + width;
                        width
                    } else if let Some(run) = text_runs.get(entity) {
                        if previous_font != Some((run.face.font_name.clone(), run.face.font_size)) {
                            ops.push(TextOperator::SetFont(run.face.font_name.clone(), run.face.font_size));
                            previous_font = Some((run.face.font_name.clone(), run.face.font_size));
                        }

                        if previous_color != Some(run.face.color) {
                            ops.push(TextOperator::SetColor(run.face.color));
                            previous_color = Some(run.face.color);
                        }

                        let characters = &run.text[piece.start..piece.end];
                        let font = &font_map[&run.face.font_name];
                        let rtl = piece.is_rtl();

                        // the hyphen of a hyphenated word goes at its end
                        let hyphen = to_break.hyphen() && Some(piece_index) == last_piece;
                        let mut piece_width = Px(0.0);
                        if shifted && text_runs.get(entity).is_some() {
                            ops.push(TextOperator::NewLine {
                                x_offset: piece_start + shift_x - text_cursor,
                                leading: shift_y,
                            });
                            text_cursor = piece_start + shift_x;
                        }
                        let vertical = flow.is_vertical().then_some(VerticalPiece {
                            flow,
                            baseline_x: line_origin.0,
                            start_y: line_pos.y + piece_start,
                        });
                        let ops_before = ops.len();
                        // the hyphen is drawn with the font of the last letter in front of it
                        let hyphen = hyphen.then(|| {
                            let last = characters.char_indices().next_back().map(|(index, _)| piece.start + index);
                            hyphen_string(run.hyphenate_character.as_deref(), font, &run.face.fallback, last)
                        });
                        let hyphen = hyphen.as_deref();
                        let tab_widths: Vec<(usize, Px)> = if run.tab_stops.is_some() {
                            ifc.tab_widths(line.from_break, to, line.indent)
                                .filter(|(tab, _, _)| tab.element as usize == piece.element && (piece.start..piece.end).contains(&tab.char_index))
                                .map(|(tab, width, _)| (tab.char_index - piece.start, width))
                                .collect()
                        } else {
                            vec![]
                        };
                        let line_autospaces: Vec<Autospace> = autospaces_of(&ifc.autospaces, piece.element)
                            .iter()
                            .filter(|space| {
                                let place = |point: &BreakPoint| (point.element as usize, point.char_index());
                                space.is_on_line(place(&ifc.break_points[line.from_break]), place(&ifc.break_points[line.to_break]))
                            })
                            .copied()
                            .collect();
                        // (what is in front of the last tab is not stretched)
                        let stretched_from = match last_tab {
                            Some((element, _)) if piece.element < element => usize::MAX,
                            Some((element, tab)) if piece.element == element => (tab + 1).saturating_sub(piece.start),
                            _ => 0,
                        };
                        let (drawn_width, gaps) = draw_piece_in_flow(
                            characters,
                            run.face.fallback.context_of(&run.text, piece.start..piece.end),
                            font,
                            &run.face.fallback,
                            Some(piece.start),
                            &glyph_store.run(run.glyphs),
                            run.face.font_size,
                            if piece.end_space { WordSpacing::uniform(Px::ZERO) } else { word_spacing },
                            gaps_before,
                            &ifc.inter_letter_offsets(line, &piece),
                            stretched_from,
                            &tab_widths,
                            rtl,
                            hyphen,
                            (
                                if edge_pieces.0 == Some(piece_index) { edge_spacing.0 } else { Px(0.0) },
                                if edge_pieces.1 == Some(piece_index) { edge_spacing.1 } else { Px(0.0) },
                            ),
                            &line_autospaces,
                            vertical,
                            &mut ops,
                        );
                        piece_width += drawn_width;
                        gaps_before += gaps;
                        // the colour glyphs are painted over the text, at their own positions
                        color_glyphs.extend(take_color_glyphs(
                            &mut ops,
                            ops_before,
                            (line_pos.x + piece_start + physical_x, line_pos.y + line.baseline + physical_y),
                            run.face.color,
                        ));
                        if shifted {
                            // back to where the next piece starts
                            ops.push(TextOperator::NewLine {
                                x_offset: piece_width - shift_x,
                                leading: Px(0.0) - shift_y,
                            });
                            text_cursor = piece_start + piece_width;
                        }
                        if (run.background.is_some() || run.edges.is_some()) && piece_width > Px(0.0) && !flow.is_vertical() {
                            // the background of an inline box is the em box of its font, with the
                            // vertical padding and border
                            let ascent = font.scale_to_px(font.ascent(), run.face.font_size);
                            let descent = Px(0.0) - font.scale_to_px(font.descent(), run.face.font_size);
                            let x = line_pos.x + advance + physical_x;
                            let baseline_y = line_pos.y + line.baseline + physical_y;
                            let (above, below) = run.edges.map_or((Px(0.0), Px(0.0)), |edges| {
                                (edges.padding_top + edges.border[0].0, edges.padding_bottom + edges.border[2].0)
                            });
                            let (top, bottom) = (baseline_y - ascent - above, baseline_y + descent + below);
                            let mut fill = |from: (Px, Px), to: (Px, Px), thickness: Px, color| {
                                let entity = entities
                                    .build_entity()
                                    .with(
                                        components::Position { y: line_pos.y, height: Px(0.0), ..line_pos },
                                        &mut positions,
                                    )
                                    .with(
                                        components::VectorGraphics {
                                            ops: vec![GraphicsOp::Line {
                                                from_x: from.0,
                                                from_y: from.1,
                                                to_x: to.0,
                                                to_y: to.1,
                                                thickness,
                                            }],
                                            color: Some(color),
                                        },
                                        &mut graphics,
                                    )
                                    .build();
                                paint_graphics.0.push(components::PaintGraphic { entity, owner: context, line: line.entity });
                            };
                            let middle = (top + bottom) / 2.0;
                            if let Some(background) = run.background {
                                fill((x, middle), (x + piece_width, middle), bottom - top, background);
                            }
                            if let Some(edges) = run.edges {
                                let [(top_width, top_color), (right_width, right_color), (bottom_width, bottom_color), (left_width, left_color)] =
                                    edges.border;
                                if top_width > Px::ZERO {
                                    let y = top + top_width / 2;
                                    fill((x, y), (x + piece_width, y), top_width, top_color);
                                }
                                if bottom_width > Px::ZERO {
                                    let y = bottom - bottom_width / 2;
                                    fill((x, y), (x + piece_width, y), bottom_width, bottom_color);
                                }
                                if edges.left && left_width > Px::ZERO {
                                    let at = x + left_width / 2;
                                    fill((at, top), (at, bottom), left_width, left_color);
                                }
                                if edges.right && right_width > Px::ZERO {
                                    let at = x + piece_width - right_width / 2;
                                    fill((at, top), (at, bottom), right_width, right_color);
                                }
                            }
                        }
                        if !run.decoration.is_none() && piece_width > Px(0.0) && !hangs_outside {
                            let page_pos = components::Position {
                                y: line_pos.y,
                                height: Px(0.0),
                                ..line_pos
                            };
                            let x = line_pos.x + advance + physical_x;
                            let baseline = line_pos.y + line.baseline + physical_y;
                            for ((offset, thickness), enabled) in
                                decoration_lines(run.face.font_size, run.decoration, &run.decoration_style)
                            {
                                if !enabled {
                                    continue;
                                }
                                let y = baseline + offset;
                                // `offset` is down from the baseline; in a vertical flow that
                                // is to the left
                                let line_op = if flow.is_vertical() {
                                    GraphicsOp::Line {
                                        from_x: line_origin.0 - offset + physical_x,
                                        from_y: line_pos.y + advance + physical_y,
                                        to_x: line_origin.0 - offset + physical_x,
                                        to_y: line_pos.y + advance + physical_y + piece_width,
                                        thickness,
                                    }
                                } else {
                                    GraphicsOp::Line {
                                        from_x: x,
                                        from_y: y,
                                        to_x: x + piece_width,
                                        to_y: y,
                                        thickness,
                                    }
                                };
                                let entity = entities
                                    .build_entity()
                                    .with(page_pos, &mut positions)
                                    .with(
                                        components::VectorGraphics {
                                            ops: vec![line_op],
                                            color: Some(run.decoration_style.color.clone().unwrap_or(run.face.color)),
                                        },
                                        &mut graphics,
                                    )
                                    .build();
                                paint_graphics.0.push(components::PaintGraphic { entity, owner: context, line: line.entity });
                            }
                        }
                        piece_width
                    } else if let Some(&IntrinsicSize::SizeWithBaseline {
                        width,
                        height,
                        baseline,
                    }) = intrinsic_sizes.get(entity)
                    {
                        // A part of a formula has an entity of its own, which stands for the formula
                        // on this line (see `mathml::PlaceMathFragments`).
                        let runs = piece.start..piece.end;
                        let (width, height, baseline) = formula_part
                            .map_or((width, height, baseline), |part| (part.width, part.height, part.baseline));
                        let formula = entity;
                        let entity = if formula_part.is_some() {
                            entities
                                .build_entity()
                                .with(components::MathFragment { root: formula, runs: runs.clone() }, &mut math_fragments)
                                .build()
                        } else {
                            formula
                        };
                        // The contents of an `inline-block` box are placed by `PlaceInlineBlocks`.
                        let is_inline_block = computed_values
                            .get(entity)
                            .map_or(false, |style| style.box_.display.is_atomic_inline());
                        if is_inline_block {
                            ops.push(TextOperator::NewLine {
                                x_offset: advance + width - text_cursor,
                                leading: Px(0.0),
                            });
                        } else {
                            // the content of a formula is painted here, in logical order
                            ops.push(TextOperator::Embed {
                                entity,
                                x: line_pos.x + advance + width,
                                y: line_pos.y + line.baseline,
                            });
                            previous_font = None;
                            previous_color = None;
                        }
                        text_cursor = advance + width;

                        if !is_inline_block {
                            inline_placements.0.push((entity, line.entity));
                            let mut position = Position {
                                x: line_pos.x + advance + physical_x,
                                y: line_pos.y + line.baseline - baseline + physical_y,
                                width,
                                height,
                                ..paragraph_pos.unwrap()
                            };
                            if let Some(decoration) = decorations.get(formula) {
                                position = super::mathml::content_box(position, decoration);
                            }
                            positions.insert(entity, position).unwrap();
                            // (what refers to the element, like a link to it, finds its first part)
                            if formula_part.is_some() && runs.start == 0 {
                                positions.insert(formula, position).unwrap();
                            }
                        }
                        width
                    } else {
                        log::error!("unsopported inline element type");
                        Px(0.0)
                    };
                    advance += piece_width;

                    // Extend the interval of the hyperlink this piece belongs to, if any.
                    if piece_width > Px(0.0) && !hangs_outside {
                        let link = if let Some(&body) = footnotes.get(&entity) {
                            text_runs.get(entity)
                                .filter(|run| run.text != components::FootnoteCall::SUPPRESSED_TEXT)
                                .map(|run| (LineLink::Footnote { body, call: &run.text }, structure.link_node(entity)))
                        } else {
                            entity_hrefs.href_of(entity)
                                .map(|href| (LineLink::Href(href), structure.link_node(entity)))
                        };
                        if let Some((target, node)) = link {
                            match link_intervals.last_mut() {
                                Some(interval)
                                    if interval.0 == target
                                        && interval.1 == node
                                        && interval.3 == piece_start + shift_x
                                        && interval.4 == cross_shift =>
                                {
                                    interval.3 = advance + shift_x;
                                }
                                _ => link_intervals.push((
                                    target,
                                    node,
                                    piece_start + shift_x,
                                    advance + shift_x,
                                    cross_shift,
                                )),
                            }
                        }
                    }
                }

                // The white space or the new line that the line breaks at is a part of the text,
                // though it is not on the line: a space behind the end of the line stands for it.
                // Without it the words on both sides are one word for whoever reads the text in
                // the order of the structure, and tagged PDF has to say where words end.
                if line_num + 1 < lines.len()
                    && let Some((element, start, text)) = ifc.line_separator(line, &text_runs)
                    && let Some(run) = text_runs.get(elements[element])
                {
                    // The font of the last glyph, so that no font is in the file for a space: all of
                    // the text can be drawn with fallback fonts.
                    let drawn = ops.last_font().map(|(name, size)| (name.clone(), size));
                    let faces = [drawn, Some(previous_font.clone().unwrap_or_else(|| (run.face.font_name.clone(), run.face.font_size)))];
                    let space = faces.into_iter().flatten().find_map(|face| {
                        let font = font_map.get(&face.0)?;
                        let space = font.blank_space()?;
                        Some((space, font.scale_to_px(font.advance(space), face.1), face))
                    });
                    if let Some((space, space_width, face)) = space {
                        match (open_tag, structure.content_tag(elements[element], start)) {
                            (Some((open, open_end)), Some(tag)) if open.slot == tag.slot && start >= open_end => {
                                open_tag = Some((open, to_break.char_index()));
                            }
                            (_, Some(tag)) => {
                                if open_tag.is_some() {
                                    ops.push(TextOperator::EndMarkedContent);
                                }
                                ops.push(TextOperator::BeginTag(tag));
                                open_tag = Some((tag, to_break.char_index()));
                            }
                            // (a `<br>` that has no place of its own in the structure)
                            (_, None) => {}
                        }
                        let mut back = None;
                        if ifc.is_rtl_line(line) && !flow.is_vertical() {
                            // the end of the line is on the left
                            let start = ifc.line_start_offset(line_num, line_size, word_spacing);
                            back = Some(start - space_width - text_cursor);
                        }
                        if let Some(x_offset) = back {
                            ops.push(TextOperator::NewLine { x_offset, leading: Px(0.0) });
                        }
                        if previous_font.as_ref() == Some(&face) {
                            ops.push_separator(space, text);
                        } else {
                            // (a piece that ends in a fallback font goes back to its own behind it)
                            if back.is_none() && matches!(ops[..], [.., TextOperator::KernedGlyphs(range), TextOperator::SetFont(..)] if range.start < range.end) {
                                ops.pop();
                            } else {
                                ops.push(TextOperator::SetFont(face.0.clone(), face.1));
                            }
                            ops.push_separator(space, text);
                            match &previous_font {
                                Some((name, size)) => ops.push(TextOperator::SetFont(name.clone(), *size)),
                                None => previous_font = Some(face),
                            }
                        }
                        // (the same way back: the places of the next lines are rounded as without it)
                        if let Some(x_offset) = back {
                            ops.push(TextOperator::NewLine { x_offset: Px(0.0) - x_offset, leading: Px(0.0) });
                        }
                    }
                }

                if let Some(next_line) = lines.get(line_num + 1).filter(|_| !flow.is_vertical()) {
                    let next_line_pos = *positions.get(next_line.entity).unwrap();
                    // The next line is below this one, unless a column ends between them: then it
                    // is at the top of the next column, where its position says. (On another
                    // page it starts a paragraph of its own.)
                    let below = next_line_pos.page != line_pos.page
                        || next_line_pos.y == line_pos.y + line.height;
                    let leading = if below {
                        (line.height - line.baseline) + next_line.baseline
                    } else {
                        (next_line_pos.y + next_line.baseline) - (line_pos.y + line.baseline)
                    };
                    ops.push(TextOperator::NewLine {
                        x_offset: next_line_pos.x - line_pos.x - text_cursor,
                        leading,
                    });
                }

                // Convert the intervals of this line into clickable areas for the hyperlinks.
                for (target, node, start, end, down) in link_intervals.drain(..) {
                    if end <= start {
                        continue;
                    }
                    let (href, destination) = match target {
                        LineLink::Href(href) => (href.to_owned(), None),
                        LineLink::Footnote { body, call } => {
                            // Pagination positions the note's original box at its first fragment.
                            let Some(&Position { page, x, y, .. }) = positions.get(body) else {
                                continue;
                            };
                            let destination = components::GoToDestination { page, x, y, structure: structure.target(body) };
                            (format!("Footnote {call}"), Some(destination))
                        }
                    };
                    hyperlinks.0.push(Hyperlink {
                        page: line_pos.page,
                        rect: if flow.is_vertical() {
                            Rect {
                                x: line_pos.x + down,
                                y: line_pos.y + start,
                                width: line_pos.width,
                                height: end - start,
                            }
                        } else {
                            Rect {
                                x: line_pos.x + start,
                                y: line_pos.y + down,
                                width: end - start,
                                height: line.height,
                            }
                        },
                        href,
                        destination,
                        node,
                        container: context,
                    });
                }
            }
            if open_tag.take().is_some() {
                ops.push(TextOperator::EndMarkedContent);
            }
            if let Some(pos) = paragraph_pos {
                let paragraph = entities
                    .build_entity()
                    .with(pos, &mut positions)
                    .with(
                        Paragraph {
                            start_pos: paragraph_start,
                            ops,
                            color_glyphs,
                        },
                        &mut paragraphs,
                    )
                    .build();
                paint_paragraphs.0.push(components::PaintParagraph {
                    paragraph, owner: context, first_line: paragraph_first_line.expect("paragraph has a first line"), marker: false,
                });
            }
        }
        // The break points are only needed to make the line boxes. They are freed, so that they
        // are not alive together with the text operators of the paragraphs.
        *break_store = BreakPointStore::default();
    }
}

/// The vertical offset from the baseline (positive is down) and the thickness of the lines drawn
/// for a text decoration, together with whether each of the lines is enabled.
pub(super) fn decoration_lines(
    font_size: Px,
    decoration: crate::style::properties::specified::TextDecoration,
    style: &components::DecorationStyle,
) -> [((Px, Px), bool); 3] {
    let thickness = style.thickness.unwrap_or_else(|| (font_size * 0.06).max(Px(1.0)));
    // the underline of an offset starts at the offset, and one of `auto` is centred on its place
    let underline = match style.underline_offset {
        Some(offset) => offset + thickness / 2.0,
        None => font_size * 0.12 + thickness / 2.0,
    };
    [
        ((underline, thickness), decoration.underline),
        ((-(font_size * 0.3), thickness), decoration.line_through),
        ((-(font_size * 0.8), thickness), decoration.overline),
    ]
}

/// The text of an inserted hyphen as far as extraction is concerned: a hyphen that exists only
/// because of a line break must not be taken for a hyphen of the word.
const SOFT_HYPHEN: &str = "\u{AD}";

/// Accumulates unrounded glyph advances with a common denominator of Fixed::PER_EM.
/// Each recorded position is rounded to the subpixel grid once.
#[derive(Debug, Copy, Clone, Default)]
struct Pen(i64);

impl Pen {
    fn px(self) -> Px {
        Px::from_ratio(self.0, i64::from(Fixed::PER_EM))
    }

    fn plus_fixed(self, fixed: i64, font_size: Px) -> Pen {
        Pen(self.0.saturating_add(fixed.saturating_mul(i64::from(font_size.to_subpixels()))))
    }
}

impl std::ops::AddAssign<Px> for Pen {
    fn add_assign(&mut self, width: Px) {
        *self = *self + width;
    }
}

impl std::ops::Add<Px> for Pen {
    type Output = Pen;

    fn add(self, width: Px) -> Pen {
        self.plus_fixed(i64::from(Fixed::PER_EM), width)
    }
}

/// A text that is set on one line in one go.
pub(super) struct ShapedLine {
    /// The operators that draw the text, from the font and the color to the last glyph.
    pub ops: TextOps,
    pub width: Px,
    /// The colour glyphs of the text, relative to the start of the text on the baseline.
    pub color_glyphs: Vec<PlacedColorGlyph>,
}

/// Sets `text` in the face `face` on one line: the text is reordered by the bidirectional
/// algorithm (`rtl` is the direction of the paragraph), every run is shaped in its direction and
/// the runs are drawn in visual order. The markers of list items and the margin boxes of pages
/// are set like this.
pub(super) fn shape_line(text: &str, font: &Font, face: &components::TextFace, rtl: bool) -> ShapedLine {
    shape_line_in_flow(text, font, face, rtl, None)
}

/// The same for a line that is `vertical`.
fn shape_line_in_flow(text: &str, font: &Font, face: &components::TextFace, rtl: bool, vertical: Option<VerticalPiece>) -> ShapedLine {
    use unicode_bidi::{BidiInfo, Level};

    let info = BidiInfo::new(text, Some(if rtl { Level::rtl() } else { Level::ltr() }));
    let mut ops = TextOps::default();
    // (a piece for every run of a direction, and one more for the operators that the margin
    // boxes put around the text)
    let runs = 1 + info.levels.windows(2).filter(|pair| pair[0] != pair[1]).count();
    ops.reserve_for_text(text.len(), runs + 1);
    ops.push(TextOperator::SetFont(face.font_name.clone(), face.font_size));
    ops.push(TextOperator::SetColor(face.color));
    let mut width = Px(0.0);
    let mut color_glyphs = Vec::new();
    let autospaces = autospace::in_text(text, face, |at| info.levels[at].number());
    for paragraph in &info.paragraphs {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        let count = runs.len();
        for (number, run) in runs.into_iter().enumerate() {
            let ops_before = ops.len();
            let rtl = levels[run.start].is_rtl();
            let half = |ch: Option<char>| ch.map_or(Px(0.0), |ch| face.fallback.half_spacing(ch, face.font_size));
            let characters = &text[run.clone()];
            let (first, last) = (half(characters.chars().next()), half(characters.chars().next_back()));
            let (left, right) = if rtl { (last, first) } else { (first, last) };
            let (run_width, _) = draw_piece_in_flow(
                characters, ("", ""), font, &face.fallback, Some(run.start), &super::text::RunGlyphs::default(), face.font_size,
                WordSpacing::uniform(Px(0.0)), 0, &[], 0, &[], rtl, None,
                (if number == 0 { left } else { Px(0.0) }, if number + 1 == count { right } else { Px(0.0) }),
                &autospaces, vertical.map(|piece| VerticalPiece { start_y: piece.start_y + width, ..piece }), &mut ops,
            );
            color_glyphs.extend(take_color_glyphs(&mut ops, ops_before, (width, Px(0.0)), face.color));
            width += run_width;
        }
    }
    ShapedLine { ops, width, color_glyphs }
}

/// Draws `characters`, which start at the byte `at` of the text that `fonts` is for (if they are
/// part of it), with `font` (and its fallback fonts) by appending the text operators to
/// `ops` and returns the width of the text. `word_spacing` is added to every space and in front
/// of the characters at the byte offsets `inter_letter` (see `BreakPoint::inter_letter`), which
/// are inside of `characters`. Right-to-left text (`rtl`) is shaped right-to-left and its glyphs
/// are drawn in reverse logical order.
pub(super) fn shape_piece(
    characters: &str,
    font: &Font,
    fonts: &crate::layout::text::fallback::TextFonts,
    at: Option<usize>,
    font_size: Px,
    word_spacing: Px,
    inter_letter: &[usize],
    rtl: bool,
    ops: &mut TextOps,
) -> Px {
    shape_piece_in_flow(characters, font, fonts, at, font_size, word_spacing, inter_letter, rtl, None, None, ops)
}

/// Where a piece of a vertical line is on the page, to draw its upright characters.
#[derive(Debug, Copy, Clone)]
pub(super) struct VerticalPiece {
    pub flow: super::writing_mode::Flow,
    /// The physical `x` of the baseline of the line.
    pub baseline_x: Px,
    /// The physical `y` of the start of the piece.
    pub start_y: Px,
}

/// The distance of the center of the em box of an ideograph above its baseline, in em.
/// (The em box of the fonts of the CJK scripts goes from 0.12 em below the baseline to 0.88 em
/// above it.)
const IDEOGRAPHIC_CENTER: f32 = 0.38;

/// Like [`shape_piece`]. In a vertical line (`vertical`), the characters that stand upright are
/// drawn with a text matrix of their own, whose origin puts the center of their em box on the
/// center of the line, while the others are turned with the line.
///
/// A `hyphen` is the hyphen of a line that breaks inside of a word (see `hyphen_string`),
/// drawn behind the characters: it is shaped with them, so that it is kerned with the letters in
/// front of it, and is part of the width that is returned. It is not part of the text: the
/// glyph stands for a soft hyphen.
/// The text that a line that breaks inside of a word ends in: the `hyphenate-character` of the
/// text, or, for `auto`, the hyphen of the font that draws the last letter (see
/// [`hyphen_character`]). `last` is the byte offset of the last letter in the text of the run.
fn hyphen_string<'a>(
    specified: Option<&'a str>,
    font: &Font,
    fonts: &crate::layout::text::fallback::TextFonts,
    last: Option<usize>,
) -> std::borrow::Cow<'a, str> {
    match specified {
        Some(text) => std::borrow::Cow::Borrowed(text),
        None => std::borrow::Cow::Owned(hyphen_character(font, fonts, last).to_string()),
    }
}

pub(super) fn shape_piece_in_flow(
    characters: &str,
    font: &Font,
    fonts: &crate::layout::text::fallback::TextFonts,
    at: Option<usize>,
    font_size: Px,
    word_spacing: Px,
    inter_letter: &[usize],
    rtl: bool,
    hyphen: Option<&str>,
    vertical: Option<VerticalPiece>,
    ops: &mut TextOps,
) -> Px {
    draw_piece_in_flow(characters, ("", ""), font, fonts, at, &super::text::RunGlyphs::default(), font_size, WordSpacing::uniform(word_spacing), 0, inter_letter, 0, &[], rtl, hyphen, (Px(0.0), Px(0.0)), &[], vertical, ops).0
}

/// The glyphs of the piece `characters` of a text run, which starts at the byte `at` of the
/// text and is between `context` in it, in logical order and with clusters in `characters`, appended to `out`: taken from
/// `run_glyphs`, the glyphs of the whole text (see `TextRun::glyphs`), where the piece can be cut
/// out of them, and shaped otherwise. Only the end of the word in front of a `hyphen` is shaped
/// with it, as `FindPossibleLineBreaks` measures it.
#[allow(clippy::too_many_arguments)]
fn piece_glyphs(
    characters: &str,
    context: (&str, &str),
    font: &Font,
    fonts: &crate::layout::text::fallback::TextFonts,
    at: Option<usize>,
    run_glyphs: &super::text::RunGlyphs<'_>,
    rtl: bool,
    hyphen: Option<&str>,
    out: &mut Vec<(super::text::GlyphPosition, super::text::GlyphInfo)>,
) {
    // the glyphs of the text from `start` to `end` of the run, if they are the ones the text
    // would get shaped on its own: the first glyph at `start` and the first one behind `end`
    // must start a cluster where the text is safe to break (an end without glyphs behind it is
    // the end of the text, or new lines that have none)
    let stored = run_glyphs.glyphs();
    let cut = |start: usize, end: usize| -> Option<std::ops::Range<usize>> {
        let first = stored.partition_point(|glyph| (glyph.cluster as usize) < start);
        let last = stored.partition_point(|glyph| (glyph.cluster as usize) < end);
        let safe = |glyph: usize, at: usize| {
            stored.get(glyph).is_none_or(|glyph| glyph.cluster as usize == at && !glyph.unsafe_to_break())
        };
        (first < last && safe(first, start) && safe(last, end)).then_some(first..last)
    };
    let take = |glyphs: std::ops::Range<usize>, start: usize, out: &mut Vec<_>| {
        run_glyphs.extend_into(glyphs, start as u32, out);
    };
    let Some(at) = at.filter(|_| !run_glyphs.is_empty() && !characters.is_empty()) else {
        match hyphen {
            Some(hyphen) => shape_hyphenated_into(characters, hyphen, context, font, fonts, at, rtl, out),
            None => shape_in_context_into(characters, context, font, fonts, at, rtl, out),
        }
        return;
    };
    let end = at + characters.len();
    match hyphen {
        None => match cut(at, end) {
            Some(glyphs) => take(glyphs, at, out),
            None => shape_in_context_into(characters, context, font, fonts, Some(at), rtl, out),
        },
        Some(hyphen) => {
            // the word in front of the hyphen (as in `FindPossibleLineBreaks`)
            let word_start = characters.rfind(char::is_whitespace).map_or(0, |index| {
                index + characters[index..].chars().next().map_or(1, char::len_utf8)
            });
            match cut(at, at + word_start).filter(|_| word_start > 0) {
                Some(glyphs) => {
                    take(glyphs, at, out);
                    let from = out.len();
                    shape_hyphenated_into(&characters[word_start..], hyphen, (&characters[..word_start], context.1), font, fonts, Some(at + word_start), rtl, out);
                    for (_, info) in &mut out[from..] {
                        info.cluster += word_start as u32;
                    }
                }
                None => shape_hyphenated_into(characters, hyphen, context, font, fonts, Some(at), rtl, out),
            }
        }
    }
}

/// [`shape_piece_in_flow`] for a piece of a text run whose glyphs are `run_glyphs` (see
/// [`piece_glyphs`]).
#[allow(clippy::too_many_arguments)]
fn draw_piece_in_flow(
    characters: &str,
    context: (&str, &str),
    font: &Font,
    fonts: &crate::layout::text::fallback::TextFonts,
    at: Option<usize>,
    run_glyphs: &super::text::RunGlyphs<'_>,
    font_size: Px,
    word_spacing: WordSpacing,
    gaps_before: usize,
    inter_letter: &[usize],
    // where the text starts that `word_spacing` stretches, and the places and widths of its tabs
    stretched_from: usize,
    tab_widths: &[(usize, Px)],
    rtl: bool,
    hyphen: Option<&str>,
    // the letter spacing at the left and at the right that the piece loses at the edge of a line
    edge_spacing: (Px, Px),
    // the spaces of `text-autospace` that the line has, by their places in the text of the run
    autospaces: &[Autospace],
    vertical: Option<VerticalPiece>,
    ops: &mut TextOps,
) -> (Px, usize) {
    // the characters and the hyphen: the offsets of the clusters are in this text
    let mut with_hyphen = String::new();
    let (characters_end, text) = match hyphen {
        Some(hyphen) => {
            with_hyphen.reserve(characters.len() + hyphen.len());
            with_hyphen.push_str(characters);
            with_hyphen.push_str(hyphen);
            (characters.len(), with_hyphen.as_str())
        }
        None => (characters.len(), characters),
    };
    let is_hyphen = |cluster: usize| hyphen.is_some() && cluster >= characters_end;
    // lines that run upwards or right-to-left in a vertical flow are not supported
    let vertical = vertical.filter(|_| !rtl);
    let is_upright = |cluster: usize| {
        vertical.is_some()
            && fonts.orientation.is_some_and(|orientation| {
                text[cluster..]
                    .chars()
                    .next()
                    .is_some_and(|ch| super::writing_mode::is_upright(ch, orientation))
            })
    };
    let is_invisible = |info: &super::text::GlyphInfo| {
        text[info.cluster as usize..]
            .chars()
            .next()
            .is_some_and(is_invisible_formatting)
    };
    // the glyphs go to a buffer that is reused for the next piece
    let mut shaped = SHAPED_SCRATCH.with(|scratch| std::mem::take(&mut *scratch.borrow_mut()));
    shaped.clear();
    piece_glyphs(characters, context, font, fonts, at, run_glyphs, rtl, hyphen, &mut shaped);
    // (an invisible character can have an advance, from `letter-spacing`: it makes the room for
    // the edges of an inline box)
    let invisible_advance: i64 = shaped.iter().filter(|(_, info)| is_invisible(info)).map(|(pos, _)| i64::from(pos.x_advance.0)).sum();
    shaped.retain(|(_, info)| !is_invisible(info));

    // Glyphs of characters that `font` has no glyph for come from its fallback fonts. The font
    // is switched for them and switched back to `font` at the end of the piece.
    // (borrowed from the shared set: copying the list of fonts allocated for every piece)
    let fallback_set = font.fallback_set(&fonts.key);
    let fallbacks = &fallback_set.fonts;
    let font_at = |index: u16| -> &Font {
        match index {
            0 => font,
            n => &fallbacks[n as usize - 1],
        }
    };

    // the glyphs of this piece start here: they are the ones that the piece's text is for
    let first_glyph = ops.glyphs.len();

    let gap_offset = |gaps| word_spacing.before(gaps_before + gaps);
    // Keep individual glyph gaps equal in font space. Layout uses the rounded
    // cumulative pixel adjustment when placing the piece on the line.
    let gap_in_font_units =
        if font_size == Px::ZERO {
            0.0
        } else {
            let em = f64::from(font_size.to_subpixels());
            1000.0 * f64::from(word_spacing.slack.to_subpixels()) / (em * f64::from(word_spacing.gaps))
        };

    // First the glyphs are placed in visual order (left to right) to find where each is drawn,
    // into a buffer that is reused for the next piece.
    let mut placed = PLACED_SCRATCH.with(|scratch| std::mem::take(&mut *scratch.borrow_mut()));
    placed.clear();
    // the width of the piece: the sum of the advances of its glyphs (exactly, as the break points
    // sum them up) and the number of gaps that get `word_spacing`
    let mut glyph_advance: i64 = invisible_advance;
    let mut spaced_gaps = 0;
    let mut tabs_width = Px(0.0);
    let in_font_units = |width: Px| {
        if font_size > Px::ZERO { 1000.0 * f64::from(width.to_subpixels()) / f64::from(font_size.to_subpixels()) } else { 0.0 }
    };
    // (exactly the half that the glyphs have, so that the first one starts at the edge)
    let trimmed = |width: Px| {
        if width == Px(0.0) || fonts.letter_spacing == 0.0 {
            in_font_units(width)
        } else {
            super::text::half_spacing(fonts.letter_spacing).units().0
        }
    };
    let mut pen = FontUnit(-trimmed(edge_spacing.0));
    // The spaces of `text-autospace` as the glyph that they are next to, in visual order, whether they
    // are at its right, and their width
    let autospaces: Vec<(usize, bool, Fixed)> = autospaces
        .iter()
        .filter_map(|space| {
            let start = at.unwrap_or(0);
            if !(start..start + characters_end).contains(&space.start) {
                return None;
            }
            let index_of = |byte: usize| shaped.partition_point(|(_, info)| (info.cluster as usize) + start < byte);
            let (first, end) = (index_of(space.start), index_of(space.end));
            let glyph = if space.right != rtl { end.checked_sub(1)? } else { first };
            (first < end).then(|| (if rtl { shaped.len() - 1 - glyph } else { glyph }, space.right, space.width))
        })
        .collect();
    let autospace_at = |index: usize, right: bool| -> Fixed {
        Fixed(autospaces.iter().filter(|space| (space.0, space.1) == (index, right)).map(|space| space.2.0).sum())
    };
    let mut previous_cluster: Option<usize> = None;
    let mut glyphs = shaped.iter();
    let visual_order = std::iter::from_fn(|| if rtl { glyphs.next_back() } else { glyphs.next() });
    for (index, (pos, glyph_info)) in visual_order.enumerate() {
        // The gap in front of the character at an inter-letter break is between this glyph and
        // the one before it (on the left), whichever the direction of the text.
        let cluster = glyph_info.cluster as usize;
        if let Some(previous) = previous_cluster.filter(|_| word_spacing.slack != Px::ZERO) {
            let (low, high) = (previous.min(cluster), previous.max(cluster));
            let gaps = inter_letter
                .iter()
                .filter(|&&offset| low < offset && offset <= high && offset >= stretched_from)
                .count();
            pen.0 += gaps as f64 * gap_in_font_units;
            spaced_gaps += gaps;
        }
        previous_cluster = Some(cluster);

        let (space_before, space_behind) = (autospace_at(index, false), autospace_at(index, true));
        glyph_advance += i64::from(pos.x_advance.0) + i64::from(space_before.0) + i64::from(space_behind.0);
        pen.0 += space_before.units().0;
        placed.push(PlacedGlyph {
            glyph: GlyphIndex(glyph_info.codepoint),
            font: glyph_info.font,
            cluster,
            x: FontUnit(pen.0 + pos.x_offset.units().0),
            rise: pos.y_offset.units(),
        });
        pen.0 += pos.x_advance.units().0 + space_behind.units().0;
        if let Some(&(_, width)) = tab_widths.iter().find(|&&(at, _)| at == cluster) {
            tabs_width += width;
            pen.0 += in_font_units(width);
            continue;
        }
        // adjust the width of space glyphs to allow text justification
        if word_spacing.slack != Px::ZERO && cluster >= stretched_from && text[cluster..].starts_with(char::is_whitespace) {
            pen.0 += gap_in_font_units;
            spaced_gaps += 1;
        }
    }
    pen.0 += invisible_advance as f64 / f64::from(Fixed::PER_UNIT) - trimmed(edge_spacing.1);
    let extra = gap_offset(spaced_gaps) - gap_offset(0) + tabs_width - edge_spacing.0 - edge_spacing.1;
    let advance = (Pen::default() + extra).plus_fixed(glyph_advance, font_size).px();
    let piece_end = pen;

    // The glyphs are written in visual order, and the piece says in which direction its text
    // goes. Each kern moves the pen to where its glyph is drawn.
    // The clusters of the glyphs are offsets in the text of their piece: the hyphen is a piece
    // of its own that starts at 0.
    let piece_cluster = |cluster: usize| (if is_hyphen(cluster) { cluster - characters_end } else { cluster }) as u32;
    let mut out = GlyphRunWriter::new(ops);
    let mut current_font = 0u16;
    let mut rise = FontUnit(0.0);
    // where the pen is after the last glyph
    let mut pen = FontUnit(0.0);
    for glyph in &placed {
        if glyph.font != current_font {
            out.flush(ops);
            current_font = glyph.font;
            ops.push(TextOperator::SetFont(
                font_at(current_font).postscript_name(),
                font_size,
            ));
        }
        let glyph_font = font_at(current_font);

        if let (Some(piece), true) = (vertical, is_upright(glyph.cluster)) {
            out.flush(ops);
            let advance = glyph_font.advance(glyph.glyph);
            let advance_px = glyph_font.scale_to_px(advance, font_size);
            let along = piece.start_y + glyph_font.scale_to_px(glyph.x, font_size);
            // the center of the em box goes to the center of the line, on the baseline plus
            // the distance of the center of the em box above it
            let center = IDEOGRAPHIC_CENTER * font_size;
            let center_x = piece.baseline_x + center;
            ops.push(TextOperator::SetTransform(components::TransformMatrix {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: center_x - advance_px / 2,
                f: along + advance_px / 2 + center,
            }));
            ops.push_glyph(glyph.glyph, piece_cluster(glyph.cluster));
            out.skip_pushed(ops);
            // back to the line, behind the glyph
            let [a, b, c, d] = piece.flow.text_matrix();
            pen = FontUnit(glyph.x.0 + advance.0);
            ops.push(TextOperator::SetTransform(components::TransformMatrix {
                a,
                b,
                c,
                d,
                e: piece.baseline_x,
                f: piece.start_y + glyph_font.scale_to_px(pen, font_size),
            }));
            continue;
        }

        // In `TJ`, a positive kern moves the pen to the left.
        out.kern(FontUnit(pen.0 - glyph.x.0));
        // fonts have rounding noise in their anchors; below 1/1000 em a rise is invisible
        if (glyph.rise - rise).0.abs() >= 1.0 {
            out.flush(ops);
            rise = glyph.rise;
            ops.push(TextOperator::SetRise(font_size * (rise.0 as f32 / 1000.0)));
        }
        out.glyph(ops, glyph.glyph, piece_cluster(glyph.cluster));
        if vertical.is_none() && glyph_font.is_color_glyph(glyph.glyph) {
            ops.push(TextOperator::ColorGlyph {
                font: glyph_font.postscript_name(),
                glyph: glyph.glyph,
                size: font_size,
                dx: glyph_font.scale_to_px(glyph.x, font_size),
                rise: glyph_font.scale_to_px(glyph.rise, font_size),
            });
        }
        pen = FontUnit(glyph.x.0 + glyph_font.advance(glyph.glyph).0);
    }
    // the text that follows continues from the end of the piece on the baseline
    out.kern(FontUnit(pen.0 - piece_end.0));
    out.flush(ops);
    // The glyphs of the hyphen are at the end of the glyphs of the piece, or at its start in
    // right-to-left text. They are a piece of their own that stands for a soft hyphen.
    let hyphen_glyphs = placed.iter().filter(|glyph| is_hyphen(glyph.cluster)).count();
    let glyphs = first_glyph..ops.glyphs.len();
    let split = if rtl { glyphs.start + hyphen_glyphs } else { glyphs.end - hyphen_glyphs };
    // (the new line that ends the line is not the text of its last glyph, see `line_separator`)
    let characters = characters.trim_end_matches('\n');
    if rtl {
        ops.push_piece(glyphs.start..split, SOFT_HYPHEN, true, PieceKind::Inserted);
        ops.push_piece(split..glyphs.end, characters, true, PieceKind::Shaped);
    } else {
        ops.push_piece(glyphs.start..split, characters, false, PieceKind::Shaped);
        ops.push_piece(split..glyphs.end, SOFT_HYPHEN, false, PieceKind::Inserted);
    }
    if rise.0 != 0.0 {
        ops.push(TextOperator::SetRise(Px(0.0)));
    }
    if current_font != 0 {
        ops.push(TextOperator::SetFont(font.postscript_name(), font_size));
    }

    SHAPED_SCRATCH.with(|scratch| *scratch.borrow_mut() = shaped);
    PLACED_SCRATCH.with(|scratch| *scratch.borrow_mut() = placed);
    (advance, spaced_gaps)
}

/// A glyph of a piece of a line where it is drawn (see `draw_piece_in_flow`).
struct PlacedGlyph {
    glyph: GlyphIndex,
    font: u16,
    cluster: usize,
    /// Where the pen is when the glyph is drawn, relative to the start of the piece.
    x: FontUnit,
    rise: FontUnit,
}

/// Collects glyphs and the kerns between them into `TJ` operators. The glyphs are appended to
/// `TextOps::glyphs` as they come, and `flush` ends the operator that they make up.
struct GlyphRunWriter {
    /// Where the glyphs of the operator that is being collected start.
    start: usize,
    /// The kern that goes in front of the next glyph, summed up so that a glyph gets one kern.
    pending_kern: FontUnit,
}

impl GlyphRunWriter {
    fn new(ops: &TextOps) -> Self {
        GlyphRunWriter { start: ops.glyphs.len(), pending_kern: FontUnit(0.0) }
    }

    fn kern(&mut self, kern: FontUnit) {
        self.pending_kern.0 += kern.0;
    }

    /// The pending kern in tenths of a font unit, which is reset: 0.1/1000 em is far below
    /// anything visible; the coarser values compress better.
    fn take_kern(&mut self) -> i32 {
        let tenths = (self.pending_kern.0 * 10.0).round();
        self.pending_kern = FontUnit(0.0);
        if tenths.abs() >= 1.0 { tenths as i32 } else { 0 }
    }

    fn glyph(&mut self, ops: &mut TextOps, glyph: GlyphIndex, cluster: u32) {
        let kern = self.take_kern();
        ops.glyphs.push(KernedGlyph { glyph, kern, cluster });
    }

    /// Continues after glyphs that were pushed to `ops` without this writer.
    fn skip_pushed(&mut self, ops: &TextOps) {
        self.start = ops.glyphs.len();
    }

    /// Ends the `TJ` operator of the collected glyphs and kerns and appends it to `ops`.
    fn flush(&mut self, ops: &mut TextOps) {
        let trailing_kern = self.take_kern();
        let end = ops.glyphs.len();
        if end > self.start || trailing_kern != 0 {
            ops.push(TextOperator::KernedGlyphs(GlyphRange {
                start: self.start as u32,
                end: end as u32,
                trailing_kern,
            }));
        }
        self.start = end;
    }
}

thread_local! {
    /// The glyphs of the piece that `shape_piece_in_flow` is shaping.
    static SHAPED_SCRATCH: std::cell::RefCell<Vec<(super::text::GlyphPosition, super::text::GlyphInfo)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The glyphs of the piece that `shape_piece_in_flow` places.
    static PLACED_SCRATCH: std::cell::RefCell<Vec<PlacedGlyph>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::properties::computed::Language as Lang;

    /// The operators of `ops` as the PDF writer gets them: with the `/ActualText` that the text
    /// of the glyphs needs.
    fn marked(ops: &TextOps) -> Vec<TextOperator> {
        let mut usage = crate::font_usage::FontUsage::default();
        usage.record_text(ops);
        crate::pdf::text::with_actual_text(ops, &usage).unwrap_or_else(|| ops.iter().cloned().collect())
    }

    /// Glyph clusters that a map from glyph to text cannot describe get `/ActualText`; the
    /// others go into the map, where a glyph keeps the text of its first use.
    #[test]
    fn ambiguous_clusters_get_actual_text() {
        use crate::style::properties::computed::{FontFamily, FontStyle, FontWeight};
        let font = crate::layout::text::font::system_font(
            &[FontFamily::Named("TeX Gyre Termes".into())],
            &FontWeight::NORMAL,
            &FontStyle::Normal,
        )
        .unwrap();
        let glyph = |ch: char| GlyphIndex(font.nominal_glyph(ch).unwrap());
        // "a" one glyph; "b" drawn with the glyph of "a"; "c" with two glyphs; "d" one glyph
        let mut ops = TextOps::from_ops(vec![TextOperator::SetFont(font.postscript_name(), Px(16.0))]);
        let first = ops.glyphs.len();
        for (ch, cluster) in [('a', 0), ('a', 1), ('c', 2), ('c', 2), ('d', 3)] {
            ops.glyphs.push(KernedGlyph { glyph: glyph(ch), kern: 0, cluster });
        }
        ops.push(TextOperator::KernedGlyphs(GlyphRange { start: first as u32, end: 5, trailing_kern: 0 }));
        ops.push_piece(first..ops.glyphs.len(), "abcd", false, PieceKind::Shaped);

        assert_eq!(actual_texts(&ops), ["b", "c"]);
        assert_balanced(&marked(&ops));

        let mut usage = crate::font_usage::FontUsage::default();
        usage.record_text(&ops);
        let usage = usage.font(&font.postscript_name()).unwrap();
        assert_eq!(usage.text(glyph('a')), Some("a"));
        assert_eq!(usage.text(glyph('d')), Some("d"));
        // a glyph without a text of its own gets the first text it was drawn for in a cluster
        assert_eq!(usage.text(glyph('c')), None);
        assert_eq!(usage.fallback_text(glyph('c')), Some("c"));
        assert_eq!(usage.fallback_text(glyph('a')), Some("b"));
    }

    fn font_named(family: &str) -> Font {
        use crate::style::properties::computed::{FontFamily, FontStyle, FontWeight};
        crate::layout::text::font::system_font(
            &[FontFamily::Named(family.into())],
            &FontWeight::NORMAL,
            &FontStyle::Normal,
        )
        .unwrap()
    }

    /// Operators that select `font`, as the layout starts every line.
    fn ops_for(font: &Font) -> TextOps {
        TextOps::from_ops(vec![TextOperator::SetFont(font.postscript_name(), Px(16.0))])
    }

    /// The operators `shape_piece` emits for `text`, with the width it returns.
    fn pieces(family: &str, text: &str, rtl: bool, word_spacing: Px) -> (TextOps, Px, Font) {
        let font = font_named(family);
        let fonts = crate::layout::text::fallback::TextFonts::default();
        let mut ops = ops_for(&font);
        let width = shape_piece(text, &font, &fonts, None, Px(16.0), word_spacing, &[], rtl, &mut ops);
        (ops, width, font)
    }

    /// The `/ActualText` of the marked content that the PDF writer makes for `ops`.
    fn actual_texts(ops: &TextOps) -> Vec<String> {
        marked(ops)
            .into_iter()
            .filter_map(|op| match op {
                TextOperator::BeginActualText(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Marked content is not nested and ends before the operators of the piece do.
    fn assert_balanced(ops: &[TextOperator]) {
        let mut open = false;
        for op in ops {
            match op {
                TextOperator::BeginActualText(_) | TextOperator::BeginArtifact => {
                    assert!(!open, "nested marked content: {ops:?}");
                    open = true;
                }
                TextOperator::EndMarkedContent => {
                    assert!(open, "unmatched end of marked content: {ops:?}");
                    open = false;
                }
                _ => {}
            }
        }
        assert!(!open, "marked content is not ended: {ops:?}");
    }

    /// The glyphs of the `TJ` operators, in order.
    fn glyph_count(ops: &TextOps) -> usize {
        ops.iter()
            .map(|op| match op {
                TextOperator::KernedGlyphs(range) => (range.end - range.start) as usize,
                _ => 0,
            })
            .sum()
    }

    /// The pen has to end where the returned width says it does: the glyph advances minus
    /// the kerns of the `TJ` operators is the width of the piece.
    fn net_advance(ops: &TextOps, font: &Font, size: f32) -> f32 {
        let mut total = 0.0;
        for op in ops.iter() {
            if let TextOperator::KernedGlyphs(range) = op {
                range.for_each_item(&ops.glyphs, |item| match item {
                    components::KernedItem::Glyphs(glyphs) => {
                        total += glyphs.iter().map(|g| font.advance(g.glyph).0 as f32).sum::<f32>()
                    }
                    components::KernedItem::Kern(kern) => total -= kern.0 as f32,
                });
            }
        }
        total * size / 1000.0
    }

    #[test]
    fn plain_text_has_no_marked_content() {
        let (ops, _, _) = pieces("TeX Gyre Termes", "Hello, world", false, Px(0.0));
        assert!(actual_texts(&ops).is_empty(), "{ops:?}");
        assert!(!marked(&ops).iter().any(|op| matches!(op, TextOperator::EndMarkedContent)));
        assert_eq!(glyph_count(&ops), "Hello, world".len());
    }

    /// The i-matra of "कि" comes first in the glyphs and is drawn before the consonant. Only
    /// that cluster is marked; the space between the clusters is not.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn reordered_clusters_are_wrapped_in_actual_text() {
        let (ops, _, _) = pieces("Noto Sans Devanagari", "कि पि", false, Px(0.0));
        assert_eq!(actual_texts(&ops), ["कि", "पि"]);
        let ops = marked(&ops);
        assert_balanced(&ops);
        // each cluster's glyphs are inside of its marked content, so there are at least as many
        // `TJ` operators as clusters and the first operator is the start of the first span
        let begin = ops.iter().position(|op| matches!(op, TextOperator::BeginActualText(_))).unwrap();
        let end = ops.iter().position(|op| matches!(op, TextOperator::EndMarkedContent)).unwrap();
        assert!(
            ops[begin..end].iter().any(|op| matches!(op, TextOperator::KernedGlyphs(_))),
            "{ops:?}"
        );
    }

    /// The marking of a piece does not depend on the text that comes before it in the document:
    /// the same text gets the same marked content whether or not the fonts have seen it.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn marking_does_not_depend_on_earlier_text() {
        let font = font_named("Noto Sans Devanagari");
        let fonts = crate::layout::text::fallback::TextFonts::default();
        let mut first = ops_for(&font);
        let mut second = ops_for(&font);
        for ops in [&mut first, &mut second] {
            shape_piece("कि", &font, &fonts, None, Px(16.0), Px(0.0), &[], false, ops);
        }
        let mut alone = crate::font_usage::FontUsage::default();
        alone.record_text(&first);
        let mut both = crate::font_usage::FontUsage::default();
        both.record_text(&first);
        both.record_text(&second);
        assert_eq!(
            format!("{:?}", crate::pdf::text::with_actual_text(&first, &alone)),
            format!("{:?}", crate::pdf::text::with_actual_text(&second, &both)),
        );
    }

    /// Right-to-left text, whose glyphs are in visual order, is marked with its text in logical
    /// order as a whole, marks and spaces included.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn right_to_left_pieces_get_their_logical_text() {
        for text in ["בְּרֵאשִׁית בָּרָא", "אב"] {
            let (ops, _, _) = pieces("Noto Sans Hebrew", text, true, Px(0.0));
            assert_eq!(actual_texts(&ops), [text], "{ops:?}");
            assert_balanced(&marked(&ops));
        }
    }

    /// A glyph cluster of several grapheme clusters (a Kannada conjunct with its vowel sign, a
    /// Sinhala yansaya with a vowel sign that is drawn in front of it) is marked with the text of all of them.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn actual_text_covers_the_whole_glyph_cluster() {
        let (ops, _, _) = pieces("Noto Sans Kannada", "ಎಲ್ಲಾ", false, Px(0.0));
        assert_eq!(actual_texts(&ops).concat(), "ಲ್ಲಾ", "{ops:?}");
        assert_balanced(&marked(&ops));
        // (the vowel sign is written after the conjunct and drawn in front of it)
        let (ops, _, _) = pieces("Noto Sans Sinhala", "ක්\u{200D}යෙ", false, Px(0.0));
        let texts = actual_texts(&ops);
        assert!(texts.iter().any(|text| text == "ක්\u{200D}යෙ"), "{texts:?}");
        assert_balanced(&marked(&ops));
    }

    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn two_part_vowel_signs_are_marked() {
        let (ops, _, _) = pieces("Noto Sans Bengali", "কো", false, Px(0.0));
        assert_eq!(actual_texts(&ops), ["কো"]);
        assert_balanced(&marked(&ops));
    }

    /// The glyphs are written left to right whichever direction the text has, and the kerns put
    /// the pen at the end of the piece.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn pen_ends_at_the_end_of_the_piece() {
        for (family, text, rtl, spacing) in [
            ("TeX Gyre Termes", "Hello world", false, Px(0.0)),
            ("TeX Gyre Termes", "Hello world", false, Px(3.0)),
            ("Noto Sans Hebrew", "בראשית ברא", true, Px(0.0)),
            ("Noto Sans Hebrew", "בְּרֵאשִׁית ברא", true, Px(2.5)),
        ] {
            let (ops, width, font) = pieces(family, text, rtl, spacing);
            let net = net_advance(&ops, &font, 16.0);
            assert!(
                (net - width.to_px()).abs() < 0.05,
                "{family} {text:?}: net advance {net} but width {width:?}"
            );
        }
    }

    /// Right-to-left text is stored in visual order: the first glyph is the last letter.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn right_to_left_glyphs_are_in_visual_order() {
        let font = font_named("Noto Sans Hebrew");
        let (ops, _, _) = pieces("Noto Sans Hebrew", "אב", true, Px(0.0));
        let glyphs: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                TextOperator::KernedGlyphs(range) => Some(&ops.glyphs[range.start as usize..range.end as usize]),
                _ => None,
            })
            .flatten()
            .map(|g| g.glyph)
            .collect();
        let expected = [font.nominal_glyph('ב').unwrap(), font.nominal_glyph('א').unwrap()];
        assert_eq!(glyphs.iter().map(|g| g.0).collect::<Vec<_>>(), expected);
    }


    const AUTO: (usize, usize, usize) = crate::style::properties::specified::HyphenateLimitChars::AUTO;

    #[test]
    fn break_points_are_sorted_by_place_in_the_order_they_were_found() {
        let point = |element: u32, char_index: usize, advance: f32| BreakPoint {
            element,
            char_index: offset(char_index),
            advance_before: Px(advance),
            advance_after: Px(advance),
            flags: BreakFlags::new(false, EmergencyBreak::No, false, false, false),
            end_width: Px(0.0),
            glue_stretch: Px(0.0),
            glue_shrink: Px(0.0),
            penalty: 0,
        };
        // the spaces of a text, its hyphenation points after them, and a forced break in front
        // of everything; two points at the same place keep their order (the advances tell them
        // apart)
        let mut points: Vec<BreakPoint> = [(0, 0, 0.0), (0, 5, 1.0), (0, 5, 2.0), (0, 12, 3.0), (0, 3, 4.0), (0, 8, 5.0), (0, 5, 6.0), (1, 0, 7.0), (0, 0, 8.0)]
            .into_iter()
            .map(|(element, char_index, advance)| point(element, char_index, advance))
            .collect();
        let mut buffer = Vec::new();
        sort_break_points(&mut points, &mut buffer);
        let sorted: Vec<_> = points.iter().map(|point| (point.element, point.char_index(), point.advance_before.to_px())).collect();
        assert_eq!(
            sorted,
            [(0, 0, 0.0), (0, 0, 8.0), (0, 3, 4.0), (0, 5, 1.0), (0, 5, 2.0), (0, 5, 6.0), (0, 8, 5.0), (0, 12, 3.0), (1, 0, 7.0)]
        );
        // (a sorted paragraph is left alone, and the buffer keeps its room)
        let room = buffer.capacity();
        sort_break_points(&mut points, &mut buffer);
        assert_eq!(buffer.capacity(), room);
    }

    #[test]
    fn hyphenation_leaves_two_characters_on_both_sides() {
        let limits = |word: &str, breaks: &[usize], limits| {
            limit_hyphenation_chars(word, WordPoints::of(breaks.iter().copied()), limits).iter().collect::<Vec<_>>()
        };
        // a-ka-de-mi-a: no break after the first or in front of the last letter
        assert_eq!(limits("akademia", &[1, 3, 5, 7], AUTO), vec![3, 5]);
        // short words are not hyphenated at all
        assert_eq!(limits("akme", &[2], AUTO), [0usize; 0]);
        // the counts are in characters, not bytes: ά is two bytes
        assert_eq!(limits("άκρας", &[2, 4], AUTO), vec![4]);
        // the limits of `hyphenate-limit-chars`: the word, and the characters before and after
        assert_eq!(limits("akademia", &[1, 3, 5, 7], (8, 3, 3)), vec![3, 5]);
        assert_eq!(limits("akademia", &[1, 3, 5, 7], (9, 2, 2)), [0usize; 0]);
        assert_eq!(limits("akademia", &[1, 3, 5, 7], (5, 4, 2)), vec![5]);
        assert_eq!(limits("akademia", &[1, 3, 5, 7], (5, 1, 1)), vec![1, 3, 5, 7]);
    }

    #[test]
    fn a_word_has_at_most_max_word_points_hyphenation_points() {
        let word = "a".repeat(100);
        let points = limit_hyphenation_chars(&word, WordPoints::of((2..90).step_by(2)), AUTO);
        assert_eq!(points.as_slice().len(), MAX_WORD_POINTS);
        // (the first ones)
        assert_eq!(points.iter().take(3).collect::<Vec<_>>(), [2, 4, 6]);
    }

    #[test]
    fn words_are_the_runs_of_letters() {
        let words = |text| word_ranges(text).collect::<Vec<_>>();
        assert_eq!(words("one, two  drei"), [(0, 3), (5, 8), (10, 14)]);
        assert_eq!(words("  über-all."), [(2, 7), (8, 11)]);
        assert_eq!(words("12 3"), []);
        assert_eq!(words(""), []);
    }

    #[test]
    fn only_short_words_keep_their_hyphenation_points() {
        assert!(word_key("hyphenation").is_some());
        assert!(word_key(&"a".repeat(MAX_CACHED_WORD)).is_some());
        assert_eq!(word_key(&"a".repeat(MAX_CACHED_WORD + 1)), None);
        assert_ne!(word_key("ab"), word_key("abc"));
        assert_eq!(word_key("ab\0"), None);
        // a long word is hyphenated all the same
        let mut dictionaries = HyphenationDictionaries::default();
        let points = dictionaries.points(&Lang::default(), "internationalizationincomprehensibilities", AUTO);
        assert!(points.as_slice().len() > 1);
        assert!(dictionaries.words.is_empty());
    }

    #[test]
    fn languages_get_their_hyphenation_dictionaries() {
        let language = |tag: &str| hyphenation_language(&Lang::from_tag(tag));
        assert_eq!(hyphenation_language(&Lang::default()), Some(Language::EnglishUS));
        assert_eq!(language("en"), Some(Language::EnglishUS));
        assert_eq!(language("en-GB"), Some(Language::EnglishGB));
        assert_eq!(language("de"), Some(Language::German1996));
        assert_eq!(language("de-CH"), Some(Language::GermanSwiss));
        assert_eq!(language("fr-CA"), Some(Language::French));
        assert_eq!(language("sr-Latn"), None);
        assert_eq!(language("ja"), None);
    }

    fn breaks(text: &str) -> Vec<usize> {
        break_opportunities_between_letters(text, WordBreak::Normal.into(), BreakContext::default(), None).collect()
    }

    #[test]
    fn ideographs_can_be_broken_between() {
        // every character is 3 bytes long
        assert_eq!(breaks("道可道"), vec![3, 6]);
    }

    #[test]
    fn closing_punctuation_does_not_start_a_line() {
        // no break in front of the comma or the full stop
        assert_eq!(breaks("道，非。名"), vec![6, 12]);
        // no break after the opening bracket
        assert_eq!(breaks("「道」"), Vec::<usize>::new());
    }

    #[test]
    fn thai_words_are_found_with_a_dictionary() {
        // ภาษา | ไทย | เป็น | ภาษา | ที่ (every character is 3 bytes long, the vowel signs too)
        let text = "ภาษาไทยเป็นภาษาที่";
        let breaks = breaks(text);
        assert!(breaks.contains(&12), "{breaks:?}");
        assert!(breaks.len() >= 3, "{breaks:?}");
        // never inside a cluster: no break in front of a vowel or tone mark
        for index in breaks {
            let next = text[index..].chars().next().unwrap();
            assert!(!matches!(next, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'));
        }
    }

    #[test]
    fn breaks_after_spaces_are_not_included() {
        assert!(breaks("a b c").is_empty());
        assert!(breaks("道 道").is_empty());
    }

    #[test]
    fn latin_words_break_after_hyphens_without_stretching() {
        assert_eq!(breaks("well-known"), vec![5]);
        assert!(!is_justified_between("well-known", 5));
    }

    fn breaks_of(text: &str, word_break: WordBreak, boundary: Option<(char, WordBreak)>) -> Vec<usize> {
        let context = BreakContext {
            before: [None, boundary.map(|(before, _)| before)],
            after: None,
            boundary: boundary.map(|(_, word_break)| word_break.into()),
        };
        break_opportunities_between_letters(text, word_break.into(), context, None).collect()
    }

    #[test]
    fn small_kana_are_letters_for_break_all() {
        // `break-all` treats all letters like ideographs, whatever `line-break` is; not punctuation
        assert_eq!(breaks_of("字っ字ー", WordBreak::BreakAll, None), vec![3, 6, 9]);
        assert_eq!(breaks_of("字、「字」", WordBreak::BreakAll, None), vec![6]);
    }

    #[test]
    fn quotation_marks_are_brackets_between_east_asian_characters() {
        // the `|` are the breaks
        for text in [
            "中”|中", "中|“中", "中’|中", "中|‘中", "中»|中", "中|“中”|中", "中，|“中。”|中", "한”|한", "あ”|ア", "中|“中",
            // not next to other characters, or at the ends of the text
            "中”X", "X”中", "X“中", "中“X", "中”", "“中", "中”1", "a”b",
            // the mark has no direction
            "中\"中",
            // punctuation keeps its rules
            "中”，|中", "中”）|中", "中|（“中", "中”|（中", "中”“中", "中”　中", "中”っ",
        ] {
            let expected: Vec<usize> = text.match_indices('|').enumerate().map(|(count, (index, _))| index - count).collect();
            assert_eq!(breaks_of(&text.replace('|', ""), WordBreak::Normal, None), expected, "{text}");
        }
        // the characters can be in the runs next to it
        let breaks = |before: [Option<char>; 2], text, after| -> Vec<usize> {
            let context = BreakContext { before, after, boundary: Some(WordBreak::Normal.into()) };
            break_opportunities_between_letters(text, WordBreak::Normal.into(), context, None).collect()
        };
        assert_eq!(breaks([Some('中'), Some('”')], "中", None), [0]);
        assert_eq!(breaks([Some('X'), Some('”')], "中", None), Vec::<usize>::new());
        assert_eq!(breaks([None, Some('中')], "”中", None), [3]);
        assert_eq!(breaks([None, Some('中')], "“", Some('中')), [0]);
        assert_eq!(breaks([None, Some('中')], "“", Some('X')), Vec::<usize>::new());
        assert_eq!(breaks([None, None], "中“", Some('中')), [3]);
    }

    #[test]
    fn line_break_decides_what_a_line_can_start_with() {
        use Strictness::{Loose, Normal, Strict};
        // the characters that a line can start with behind an ideograph from this strictness on: in
        // other languages, and in Chinese and Japanese
        let cases = [
            ("〜゠", None, Some(Normal)),
            ("‐–", Some(Loose), Some(Loose)),
            ("ぁっゃーァッㇰｧｰ", Some(Loose), Some(Loose)),
            ("々〻ゝゞヽヾ", Some(Loose), Some(Loose)),
            ("・：；･‼⁇⁈⁉！？", None, Some(Loose)),
            ("％℃‰′″￠", None, Some(Loose)),
            ("、。」）!-%…", None, None),
            ("字あア", Some(Strict), Some(Strict)),
        ];
        let breaks = |text: &str, strictness, chinese_or_japanese| -> Vec<usize> {
            let rules = BreakRules { word_break: WordBreak::Normal, strictness, chinese_or_japanese };
            break_opportunities_between_letters(text, rules, BreakContext::default(), None).collect()
        };
        for (characters, other, chinese_or_japanese) in cases {
            for (cj, from) in [(false, other), (true, chinese_or_japanese)] {
                for (ch, strictness) in characters.chars().flat_map(|ch| [Loose, Normal, Strict].map(|level| (ch, level))) {
                    let expected = from.is_some_and(|from| strictness <= from);
                    let found = breaks(&format!("字{ch}字"), strictness, cj).contains(&3);
                    assert_eq!(found, expected, "{ch} {strictness:?} {cj}");
                }
            }
        }
        for (strictness, cj) in [(Loose, false), (Loose, true), (Normal, true), (Strict, true)] {
            // between inseparable characters, and behind a prefix
            assert_eq!(breaks("……", strictness, cj) == [3], strictness == Loose, "{strictness:?}");
            assert_eq!(breaks("￥字", strictness, cj) == [3], strictness == Loose && cj, "{strictness:?} {cj}");
        }
        // the stricter rules decide between two runs
        let rules = |strictness| BreakRules { word_break: WordBreak::Normal, strictness, chinese_or_japanese: true };
        let between = |before, after| {
            let context =
                BreakContext { before: [None, Some('字')], after: None, boundary: Some(rules(before).between(rules(after))) };
            break_opportunities_between_letters("っ", rules(after), context, None).count()
        };
        assert_eq!([between(Loose, Loose), between(Loose, Strict), between(Normal, Loose)], [1, 0, 0]);
    }

    #[test]
    fn break_all_breaks_between_all_letters_and_keep_all_between_none_of_cjk() {
        assert_eq!(breaks_of("abc", WordBreak::Normal, None), Vec::<usize>::new());
        assert_eq!(breaks_of("abc", WordBreak::BreakAll, None), vec![1, 2]);
        assert_eq!(breaks_of("123", WordBreak::BreakAll, None), vec![1, 2]);
        assert_eq!(breaks_of("字字", WordBreak::Normal, None), vec![3]);
        assert_eq!(breaks_of("字字", WordBreak::KeepAll, None), Vec::<usize>::new());
        // not in front of closing punctuation, with any of them
        assert_eq!(breaks_of("字、", WordBreak::BreakAll, None), Vec::<usize>::new());
    }

    #[test]
    fn keep_all_leaves_the_breaks_after_hyphens_and_punctuation() {
        assert_eq!(breaks_of("ab-cd", WordBreak::KeepAll, None), vec![3]);
        assert_eq!(breaks_of("字字、字字", WordBreak::KeepAll, None), vec![9]);
    }

    #[test]
    fn a_break_between_two_text_runs_is_one_of_the_start_of_the_second() {
        // `foo<b>bar</b>`: no break
        assert_eq!(breaks_of("bar", WordBreak::Normal, Some(('o', WordBreak::Normal))), Vec::<usize>::new());
        // `漢字<b>漢字</b>`: one, as in one text run
        assert_eq!(breaks_of("字字", WordBreak::Normal, Some(('字', WordBreak::Normal))), vec![0, 3]);
        assert_eq!(breaks_of("字字", WordBreak::KeepAll, Some(('字', WordBreak::KeepAll))), Vec::<usize>::new());
        // `foo<span style="word-break: break-all">bar</span>`
        assert_eq!(breaks_of("bar", WordBreak::BreakAll, Some(('o', WordBreak::BreakAll))), vec![0, 1, 2]);
        // not after a space (which has a break point of its own)
        assert_eq!(breaks_of("bar", WordBreak::BreakAll, Some((' ', WordBreak::BreakAll))), vec![1, 2]);
    }

    #[test]
    fn gaps_next_to_cjk_characters_are_stretched() {
        assert!(is_justified_between("道可", 3));
        assert!(is_justified_between("道a", 3));
        assert!(is_justified_between("かな", 3));
        assert!(is_justified_between("한국", 3));
    }

    /// The operators `shape_piece_in_flow` emits for `text` with a hyphen after it.
    fn hyphenated(family: &str, text: &str, rtl: bool) -> (TextOps, Px, Font) {
        let font = font_named(family);
        let fonts = crate::layout::text::fallback::TextFonts::default();
        let mut ops = ops_for(&font);
        let width = shape_piece_in_flow(
            text, &font, &fonts, Some(0), Px(16.0), Px(0.0), &[], rtl, Some("\u{2010}"), None, &mut ops,
        );
        (ops, width, font)
    }

    /// A piece that is cut out of the glyphs of its whole text gets the glyphs that it gets
    /// shaped on its own: at every pair of places that it can start and end at, with kerns and
    /// ligatures across them, in both directions, and with a hyphen at its end.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn pieces_cut_out_of_their_text_are_shaped_like_on_their_own() {
        use crate::layout::text::{GlyphInfo, GlyphPosition};
        let summary = |glyphs: &[(GlyphPosition, GlyphInfo)]| -> Vec<(u32, u32, u16, i64, i64, i64)> {
            glyphs
                .iter()
                .map(|(position, info)| {
                    let units = |unit: FontUnit| (unit.0 * 1000.0).round() as i64;
                    (info.codepoint, info.cluster, info.font, units(position.x_advance.units()), units(position.x_offset.units()), units(position.y_offset.units()))
                })
                .collect()
        };
        for (family, text, rtl) in [
            ("TeX Gyre Termes", "AVATAR office Toffee, WAVE fiord", false),
            ("Noto Sans Hebrew", "בְּרֵאשִׁית ברא אלהים", true),
            ("DejaVu Sans", "بيت عائلة، بيتنا الكبير في المدينة", true),
        ] {
            let font = font_named(family);
            let fonts = crate::layout::text::fallback::TextFonts::default();
            let mut whole = Vec::new();
            crate::layout::text::shape_directed_into(text, &font, &fonts, Some(0), rtl, &mut whole);
            let mut store = crate::layout::text::GlyphStore::with_room_for([(text, false)]);
            let range = store.push(&whole);
            assert_ne!(range, crate::layout::text::GlyphRange::default());
            let stored = store.run(range);
            let places: Vec<usize> = text.char_indices().map(|(index, _)| index).chain([text.len()]).collect();
            let mut reused = 0;
            for (number, &start) in places.iter().enumerate() {
                for &end in &places[number + 1..] {
                    let piece = &text[start..end];
                    let context = fonts.context_of(text, start..end);
                    for hyphen in [None, Some("-")] {
                        let mut cut = Vec::new();
                        piece_glyphs(piece, context, &font, &fonts, Some(start), &stored, rtl, hyphen, &mut cut);
                        let mut alone = Vec::new();
                        match hyphen {
                            Some(hyphen) => crate::layout::text::shape_hyphenated_into(piece, hyphen, context, &font, &fonts, Some(start), rtl, &mut alone),
                            None => crate::layout::text::shape_in_context_into(piece, context, &font, &fonts, Some(start), rtl, &mut alone),
                        }
                        assert_eq!(summary(&cut), summary(&alone), "{family}: {piece:?} with hyphen {hyphen:?}");
                        reused += usize::from(hyphen.is_none() && {
                            let first = whole.partition_point(|(_, info)| (info.cluster as usize) < start);
                            whole.get(first).is_some_and(|(_, info)| info.cluster as usize == start && !info.unsafe_to_break)
                        });
                    }
                }
            }
            // (most places are safe to break: the glyphs are mostly reused)
            assert!(reused > places.len(), "{family}: only {reused} pieces start where the text is safe to break");
        }
    }

    /// The hyphen is part of the shaped text but not of the text of the word: it is a piece of
    /// its own that stands for a soft hyphen, with its own cluster.
    #[test]
    fn the_hyphen_is_a_piece_that_stands_for_a_soft_hyphen() {
        let (ops, _, font) = hyphenated("TeX Gyre Termes", "Ty", false);
        let pieces: Vec<_> = ops
            .pieces
            .iter()
            .map(|piece| (ops.piece_text(piece), piece.kind, piece.glyphs.clone()))
            .collect();
        assert_eq!(
            pieces,
            [("Ty", PieceKind::Shaped, 0..2), (SOFT_HYPHEN, PieceKind::Inserted, 2..3)]
        );
        let clusters: Vec<u32> = ops.glyphs.iter().map(|glyph| glyph.cluster).collect();
        assert_eq!(clusters, [0, 1, 0]);
        // the glyph is the one of U+2010
        let hyphen = font.nominal_glyph('\u{2010}').unwrap();
        assert_eq!(ops.glyphs[2].glyph, GlyphIndex(hyphen));
        assert_eq!(actual_texts(&ops), [SOFT_HYPHEN]);
        assert_balanced(&marked(&ops));
    }

    /// The width that is returned and the pen after the text include the hyphen.
    #[test]
    fn the_width_of_a_hyphenated_piece_includes_the_hyphen() {
        let (plain, plain_width, _) = pieces("TeX Gyre Termes", "Ty", false, Px(0.0));
        let (ops, width, font) = hyphenated("TeX Gyre Termes", "Ty", false);
        assert_eq!(glyph_count(&ops), glyph_count(&plain) + 1);
        assert!(width > plain_width);
        assert!((net_advance(&ops, &font, 16.0) - width.to_px()).abs() < 0.01);
    }

    /// In right-to-left text the hyphen is drawn first, on the left; its piece comes first too.
    #[cfg(feature = "embedded-fonts")]
    #[test]
    fn the_hyphen_of_right_to_left_text_is_on_the_left() {
        let (ops, _, _) = hyphenated("Noto Sans Hebrew", "אב", true);
        let pieces: Vec<_> = ops
            .pieces
            .iter()
            .map(|piece| (ops.piece_text(piece), piece.kind, piece.glyphs.clone(), piece.rtl))
            .collect();
        assert_eq!(
            pieces,
            [
                (SOFT_HYPHEN, PieceKind::Inserted, 0..1, true),
                ("אב", PieceKind::Shaped, 1..3, true)
            ]
        );
        // the text of the word is marked as a whole, and the hyphen is a soft hyphen
        assert_eq!(actual_texts(&ops), [SOFT_HYPHEN, "אב"]);
        assert_balanced(&marked(&ops));
    }

    /// A hyphen that was inserted does not say what text its glyph stands for in the font:
    /// hyphens that the author typed keep the text of the glyph, and need no `/ActualText`.
    #[test]
    fn an_inserted_hyphen_does_not_change_the_text_of_the_glyph() {
        let (inserted, _, font) = hyphenated("TeX Gyre Termes", "Ty", false);
        let fonts = crate::layout::text::fallback::TextFonts::default();
        let mut typed = ops_for(&font);
        shape_piece("a\u{2010}b", &font, &fonts, None, Px(16.0), Px(0.0), &[], false, &mut typed);

        let mut usage = crate::font_usage::FontUsage::default();
        usage.record_text(&inserted);
        usage.record_text(&typed);
        let glyphs = usage.font(&font.postscript_name()).unwrap();
        let hyphen = GlyphIndex(font.nominal_glyph('\u{2010}').unwrap());
        assert_eq!(glyphs.text(hyphen), Some("\u{2010}"));
        assert!(crate::pdf::text::with_actual_text(&typed, &usage).is_none());
        // the inserted one still says that it is a soft hyphen
        assert!(crate::pdf::text::with_actual_text(&inserted, &usage).is_some());
    }
}


#[cfg(test)]
mod break_point_size {
    use super::*;

    /// A paragraph has a break point for every word, and the search of the line breaker goes through
    /// them again and again: keep them small.
    #[test]
    fn a_break_point_is_32_bytes() {
        assert_eq!(std::mem::size_of::<BreakPoint>(), 32);
    }

    #[test]
    fn flags_keep_their_values_apart() {
        for kind in [EmergencyBreak::No, EmergencyBreak::BreakWord, EmergencyBreak::Anywhere] {
            for bits in 0..16u8 {
                let (forced, space, inter_letter, hyphen) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
                let point = BreakPoint {
                    element: 0,
                    char_index: 0,
                    advance_before: Px(0.0),
                    advance_after: Px(0.0),
                    flags: BreakFlags::new(forced, kind, space, inter_letter, hyphen),
                    end_width: Px(0.0),
                    glue_stretch: Px(0.0),
                    glue_shrink: Px(0.0),
                    penalty: 0,
                };
                assert_eq!(
                    (point.forced(), point.emergency(), point.space(), point.inter_letter(), point.hyphen()),
                    (forced, kind, space, inter_letter, hyphen)
                );
            }
        }
    }
}
