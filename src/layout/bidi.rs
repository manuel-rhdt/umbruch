//! Bidirectional text (https://www.w3.org/TR/css-writing-modes-3/#text-direction).
//!
//! The Unicode bidirectional algorithm (UAX #9) is run on the content of every paragraph (inline
//! formatting context) by `FindPossibleLineBreaks`:
//!
//! * The text of all text runs is joined; every other inline element (e.g. an `inline-block`)
//!   takes part as U+FFFC OBJECT REPLACEMENT CHARACTER. Inline elements with `unicode-bidi`
//!   contribute bidi control characters, which are zero-width text runs of their own (see
//!   `EntityConstructor::build_inline_formatting_context`).
//! * The resulting embedding levels are stored as runs per element
//!   (`InlineFormattingContext::bidi_runs`). Paragraphs that are completely left-to-right have
//!   no runs, and everything else works as without bidi support.
//! * Every run is shaped in its direction. Shaping returns glyphs in logical order, so line
//!   breaking, which works on the logical order, is not affected.
//! * When a line is drawn, its runs are reordered (rule L2, `visual_order`) and right-to-left
//!   runs are drawn with their glyphs reversed.
//!
//! Not supported: the line-based rule L1 except for the whitespace at the end of a line, which
//! is not drawn; mirrored glyphs and positioning of marks rely on the font (via harfbuzz).

use crate::layout::components::TextRun;
use specs::Entity;
use specs::storage::GenericReadStorage;
use unicode_bidi::{BidiInfo, Level};

/// The base direction of the lines of an inline formatting context.
#[derive(Debug, Clone, Copy, Default)]
pub struct BaseDirection {
    /// The `direction` of the block is `rtl`.
    pub rtl: bool,
    /// Every paragraph (the text between two forced line breaks) has the direction of its first
    /// strong character (`unicode-bidi: plaintext`). One without such a character has the direction
    /// of the paragraph in front of it, and the first one that of the block.
    pub plaintext: bool,
    /// All of the text that is not isolated runs in the direction of the block, whatever its
    /// characters are (`unicode-bidi: bidi-override` or `isolate-override`).
    pub bidi_override: bool,
}

/// Where a paragraph behind a forced line break starts, and its direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParagraphStart {
    /// The place of the forced break point: the element, and the byte offset in its text.
    pub element: usize,
    pub char_index: usize,
    pub rtl: bool,
}

/// The embedding levels of the content of an inline formatting context.
#[derive(Debug, Default)]
pub struct ResolvedLevels {
    /// Whether the first paragraph is right-to-left.
    pub base_rtl: bool,
    /// The paragraphs behind the first one, if one of them has another direction.
    pub later_paragraphs: Vec<ParagraphStart>,
    /// For every element: runs `(start, end, level)` of bytes of its text (`0..0` for elements
    /// that are not text runs). `None` if all of the content is left-to-right.
    pub element_runs: Option<Vec<Vec<(usize, usize, u8)>>>,
}

/// Whether the character ends a paragraph of the bidi algorithm (the class B).
fn is_paragraph_separator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}')
}

/// Runs the bidi algorithm on the content of an inline formatting context made of `elements`.
/// `is_forced_break` says which of them are a `<br>`: these end a paragraph of the algorithm, like the
/// new lines of preformatted text do.
pub fn resolve_levels(
    elements: &[Entity],
    text_runs: &impl GenericReadStorage<Component = TextRun>,
    base: BaseDirection,
    is_forced_break: impl Fn(Entity) -> bool,
) -> ResolvedLevels {
    let base_control = match base.bidi_override {
        true if base.rtl => "\u{202E}",
        true => "\u{202D}",
        false => "",
    };
    let mut text = String::from(base_control);
    // The end of a paragraph ends all embeddings and isolates. The inline boxes that are open there
    // go on in the next one, so their control characters are repeated (CSS Writing Modes 3,
    // `unicode-bidi`). `inserted` has the ranges of `text` that are no text of an element.
    let mut open: Vec<&str> = Vec::new();
    let mut inserted: Vec<(usize, usize)> = Vec::new();
    // the paragraphs: where they start in `text`, and where that is in the elements
    let mut paragraphs: Vec<(usize, usize, usize)> = vec![(0, 0, 0)];
    let mut starts = Vec::with_capacity(elements.len() + 1);
    for (index, &element) in elements.iter().enumerate() {
        starts.push(text.len());
        let Some(run) = text_runs.get(element) else {
            text.push('\u{FFFC}');
            continue;
        };
        if run.bidi_control {
            if run.text.starts_with(['\u{202C}', '\u{2069}']) {
                open.pop();
            } else {
                open.push(&run.text);
            }
        }
        let mut rest = run.text.as_str();
        while let Some(at) = rest.find(is_paragraph_separator) {
            let separator = rest[at..].chars().next().map_or(1, char::len_utf8);
            text.push_str(&rest[..at + separator]);
            rest = &rest[at + separator..];
            let start = text.len();
            paragraphs.push((start, index, run.text.len() - rest.len()));
            text.push_str(base_control);
            text.extend(open.iter().copied());
            inserted.push((start, text.len()));
        }
        text.push_str(rest);
        if is_forced_break(element) {
            let start = text.len();
            text.push('\u{2029}');
            paragraphs.push((text.len(), index, 0));
            text.push_str(base_control);
            text.extend(open.iter().copied());
            inserted.push((start, text.len()));
        }
    }
    starts.push(text.len());

    let mut levels: Vec<Level> = Vec::with_capacity(text.len());
    let mut rtl = base.rtl;
    let mut directions = Vec::with_capacity(paragraphs.len());
    for (number, &(start, element, char_index)) in paragraphs.iter().enumerate() {
        let end = paragraphs.get(number + 1).map_or(text.len(), |&(next, ..)| next);
        let paragraph = &text[start..end];
        if base.plaintext {
            rtl = match unicode_bidi::get_base_direction(paragraph) {
                unicode_bidi::Direction::Ltr => false,
                unicode_bidi::Direction::Rtl => true,
                unicode_bidi::Direction::Mixed => rtl,
            };
        }
        directions.push(ParagraphStart { element, char_index, rtl });
        let base_level = if rtl { Level::rtl() } else { Level::ltr() };
        levels.extend(BidiInfo::new(paragraph, Some(base_level)).levels);
        // Rule L1: a tab, and the spaces and the controls in front of it, have the level of the
        // paragraph. The text between two tabs is reordered on its own.
        for (at, _) in paragraph.match_indices('\t') {
            let is_moved = |ch: char| matches!(ch, ' ' | '\u{2066}'..='\u{2069}' | '\u{202A}'..='\u{202E}');
            let first = paragraph[..at].trim_end_matches(is_moved).len();
            levels[start + first..=start + at].fill(base_level);
        }
    }
    let base_rtl = directions[0].rtl;
    let mut later_paragraphs = directions.split_off(1);
    if later_paragraphs.iter().all(|paragraph| paragraph.rtl == base_rtl) {
        later_paragraphs.clear();
    }
    // (the ends of a right-to-left inline box are the other way around, whatever its text is)
    let has_rtl_box = || {
        elements.iter().any(|&element| {
            text_runs.get(element).and_then(|run| run.inline_edge).is_some_and(|edge| edge.is_rtl())
        })
    };
    if !levels.iter().any(|level| level.is_rtl()) && !has_rtl_box() {
        return ResolvedLevels {
            base_rtl,
            later_paragraphs,
            element_runs: None,
        };
    }

    let mut inserted = inserted.into_iter().peekable();
    let element_runs = elements
        .iter()
        .enumerate()
        .map(|(index, &element)| {
            let (start, end) = (starts[index], starts[index + 1]);
            if text_runs.get(element).is_none() {
                return vec![(0, 0, levels[start].number())];
            }
            let mut runs: Vec<(usize, usize, u8)> = Vec::new();
            // (the characters of the run, without the ones that were put into it)
            let mut offset = 0;
            let mut at = start;
            while at < end {
                if let Some((_, behind)) = inserted.next_if(|&(from, _)| from == at) {
                    at = behind;
                    continue;
                }
                let character = text[at..].chars().next().expect("a character in front of the end");
                let level = levels[at].number();
                match runs.last_mut() {
                    Some(run) if run.2 == level => run.1 = offset,
                    _ => runs.push((offset, offset, level)),
                }
                offset += character.len_utf8();
                at += character.len_utf8();
            }
            // the runs end after their last character
            let mut previous_start = offset;
            for run in runs.iter_mut().rev() {
                run.1 = previous_start;
                previous_start = run.0;
            }
            runs
        })
        .collect();
    ResolvedLevels {
        base_rtl,
        later_paragraphs,
        element_runs: Some(element_runs),
    }
}

/// Rule L2 of the bidi algorithm: the order in which items with the given embedding levels
/// (in logical order) are displayed from left to right, as indices into `levels`.
pub fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order = Vec::new();
    visual_order_into(levels.len(), |index| levels[index], &mut order);
    order
}

/// [`visual_order`] of `count` items, the item `index` with the level `level(index)`, into
/// `order`, which keeps its room for the next line.
pub fn visual_order_into(count: usize, level: impl Fn(usize) -> u8, order: &mut Vec<usize>) {
    order.clear();
    order.extend(0..count);
    let (Some(max), Some(min)) = ((0..count).map(&level).max(), (0..count).map(&level).min()) else {
        return;
    };
    // From the highest level to the lowest odd level, reverse every sequence of items at that
    // level or higher.
    let level_of = level;
    let lowest_odd = min | 1;
    let mut level = max;
    while level >= lowest_odd {
        let mut i = 0;
        while i < order.len() {
            if level_of(order[i]) >= level {
                let start = i;
                while i < order.len() && level_of(order[i]) >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
}

/// The place of a run that stands for an end of an inline box ([`InlineEdge`]) in a paragraph.
///
/// [`InlineEdge`]: crate::layout::components::InlineEdge
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePlace {
    /// The index of the run in the elements of the paragraph.
    pub element: usize,
    /// The elements of the box that the edge is at a side of.
    pub content: std::ops::RangeInclusive<usize>,
    /// Whether it is at the right side.
    pub right: bool,
}

/// The ends of inline boxes in the paragraph made of `elements`, inner boxes first.
pub fn edge_places(
    elements: &[Entity],
    text_runs: &impl GenericReadStorage<Component = TextRun>,
) -> Vec<EdgePlace> {
    let edges: Vec<_> = elements
        .iter()
        .enumerate()
        .filter_map(|(index, &element)| Some((index, text_runs.get(element)?.inline_edge?)))
        .collect();
    if edges.is_empty() {
        return vec![];
    }
    let index_of: std::collections::HashMap<Entity, usize> =
        elements.iter().enumerate().map(|(index, &element)| (element, index)).collect();
    let mut places: Vec<EdgePlace> = edges
        .into_iter()
        .map(|(element, edge)| {
            // (a box that is split around a block has its other end in another paragraph)
            let content = if edge.start {
                element + 1..=index_of.get(&edge.last).copied().unwrap_or(elements.len() - 1)
            } else {
                index_of.get(&edge.first).copied().unwrap_or(0)..=element.saturating_sub(1)
            };
            EdgePlace { element, content, right: edge.right }
        })
        .collect();
    places.sort_by_key(|place| place.content.end().saturating_sub(*place.content.start()));
    places
}

/// Moves the ends of inline boxes in the visual `order` of the pieces of a line to the sides of
/// their boxes: the left end of a box is in front of the leftmost piece that the line has of it,
/// and the right end behind the rightmost one (CSS 2.2, 8.6). The levels do not say that: the text
/// of a box can run against the direction of the box, or in both directions. `element` is the
/// element that a piece is of.
pub fn place_edges(order: &mut Vec<usize>, places: &[EdgePlace], element: impl Fn(usize) -> usize) {
    for place in places {
        let Some(from) = order.iter().position(|&piece| element(piece) == place.element) else { continue };
        let is_content = |&piece: &usize| place.content.contains(&element(piece));
        let to = if place.right {
            order.iter().rposition(is_content).map(|last| last + 1)
        } else {
            order.iter().position(is_content)
        };
        // (an end without any of the box on its line stays where it is)
        let Some(to) = to else { continue };
        let piece = order.remove(from);
        order.insert(if from < to { to - 1 } else { to }, piece);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_to_right_has_no_reordering() {
        assert_eq!(visual_order(&[0, 0, 0]), vec![0, 1, 2]);
        assert_eq!(visual_order(&[]), Vec::<usize>::new());
    }

    #[test]
    fn right_to_left_items_are_reversed() {
        // LTR paragraph with an RTL phrase in the middle
        assert_eq!(visual_order(&[0, 1, 1, 0]), vec![0, 2, 1, 3]);
        // RTL paragraph with an LTR phrase in the middle: the phrase keeps its order
        assert_eq!(visual_order(&[1, 2, 2, 1]), vec![3, 1, 2, 0]);
        // numbers (level 2) inside RTL text inside an LTR paragraph
        assert_eq!(visual_order(&[0, 1, 2, 1, 0]), vec![0, 3, 2, 1, 4]);
    }

    #[test]
    fn the_ends_of_a_box_go_to_its_sides() {
        let place = |element, content, right| EdgePlace { element, content, right };
        let ends = |order: &[usize], places: &[EdgePlace]| {
            let mut order = order.to_vec();
            place_edges(&mut order, places, |piece| piece);
            order
        };
        // 0 is the start of a right-to-left box of 1, 2 is its end and 3 is behind it
        let rtl = [place(0, 1..=1, true), place(2, 1..=1, false)];
        assert_eq!(ends(&[1, 2, 3, 0], &rtl), vec![2, 1, 0, 3]);
        assert_eq!(ends(&[3, 2, 1, 0], &rtl), vec![3, 2, 1, 0]);
        // two boxes around 2: the outer one has the ends 0 and 4, the inner one 1 and 3
        let nested = [place(1, 2..=2, false), place(3, 2..=2, true), place(0, 1..=3, false), place(4, 1..=3, true)];
        assert_eq!(ends(&[4, 3, 2, 1, 0], &nested), vec![0, 1, 2, 3, 4]);
        // the box is on another line
        assert_eq!(ends(&[2, 3], &[place(2, 0..=1, true)]), vec![2, 3]);
    }

    fn runs_of(texts: &[&str], base_rtl: Option<bool>) -> ResolvedLevels {
        levels_of(texts, base_rtl, false)
    }

    fn levels_of(texts: &[&str], base_rtl: Option<bool>, bidi_override: bool) -> ResolvedLevels {
        use specs::{Builder, World, WorldExt};
        let is_control = |text: &str| !text.is_empty() && text.chars().all(crate::layout::text::is_invisible_formatting);
        let mut world = World::new();
        world.register::<TextRun>();
        let elements: Vec<Entity> = texts
            .iter()
            .map(|text| {
                world
                    .create_entity()
                    .with(TextRun {
                        text: text.to_string(),
                        bidi_control: is_control(text),
                        ..Default::default()
                    })
                    .build()
            })
            .collect();
        let storage = world.read_storage::<TextRun>();
        let base = BaseDirection { rtl: base_rtl == Some(true), plaintext: base_rtl.is_none(), bidi_override };
        // (`<br>` stands for one)
        resolve_levels(&elements, &storage, base, |entity| {
            storage.get(entity).is_some_and(|run| run.text.is_empty())
        })
    }

    /// The directions of the paragraphs of the text.
    fn directions(texts: &[&str], rtl: bool) -> Vec<(usize, usize, bool)> {
        use specs::{Builder, World, WorldExt};
        let mut world = World::new();
        world.register::<TextRun>();
        let elements: Vec<Entity> = texts
            .iter()
            .map(|text| world.create_entity().with(TextRun { text: text.to_string(), ..Default::default() }).build())
            .collect();
        let storage = world.read_storage::<TextRun>();
        let base = BaseDirection { rtl, plaintext: true, bidi_override: false };
        let resolved = resolve_levels(&elements, &storage, base, |entity| storage.get(entity).unwrap().text.is_empty());
        std::iter::once((0, 0, resolved.base_rtl))
            .chain(resolved.later_paragraphs.iter().map(|start| (start.element, start.char_index, start.rtl)))
            .collect()
    }

    #[test]
    fn every_paragraph_of_plaintext_has_its_own_direction() {
        // an empty text is a `<br>`
        assert_eq!(directions(&["abc", "", "של", "", "abc"], false), [(0, 0, false), (1, 0, true), (3, 0, false)]);
        assert_eq!(directions(&["ab\nשל\ncd"], false), [(0, 0, false), (0, 3, true), (0, 8, false)]);
        // without strong characters it is the one of the paragraph in front, or of the block
        assert_eq!(directions(&["!", "", "abc", "", "!", "", "של"], true), [(0, 0, true), (1, 0, false), (3, 0, false), (5, 0, true)]);
        assert_eq!(directions(&["abc", "", "!"], false), [(0, 0, false)]);
    }

    #[test]
    fn a_break_ends_a_paragraph_and_the_boxes_around_it_go_on() {
        // the "!" is at the end of a left-to-right line, not between two right-to-left ones
        let runs = runs_of(&["של!", "", "של"], Some(false)).element_runs.unwrap();
        assert_eq!(runs, [vec![(0, 4, 1), (4, 5, 0)], vec![], vec![(0, 4, 1)]]);
        // `<bdo dir=rtl>ab<br>cd</bdo>ef`
        let runs = runs_of(&["\u{202E}", "ab", "", "cd", "\u{202C}", "ef"], Some(false)).element_runs.unwrap();
        assert_eq!([&runs[1], &runs[3], &runs[5]], [&vec![(0, 2, 1)], &vec![(0, 2, 1)], &vec![(0, 2, 0)]]);
    }

    #[test]
    fn levels_are_split_into_runs_per_element() {
        let resolved = runs_of(&["abc ", "שלום world"], Some(false));
        assert!(!resolved.base_rtl);
        let runs = resolved.element_runs.unwrap();
        assert_eq!(runs[0], vec![(0, 4, 0)]);
        // "שלום" is 8 bytes; the space after it is between R and L and gets the base level
        assert_eq!(runs[1], vec![(0, 8, 1), (8, 14, 0)]);
    }

    #[test]
    fn left_to_right_paragraphs_have_no_runs() {
        let resolved = runs_of(&["just ", "English"], Some(false));
        assert!(resolved.element_runs.is_none());
    }

    #[test]
    fn an_override_is_for_all_lines_of_the_text() {
        let runs = levels_of(&["ab\ncd", "e\u{2066}f\u{2069}"], Some(true), true).element_runs.unwrap();
        // (3 is the level of an override in a right-to-left paragraph, and the new line has 1)
        assert_eq!(runs[0], vec![(0, 2, 3), (2, 3, 1), (3, 5, 3)]);
        // what is isolated is not overridden
        assert_eq!(runs[1], vec![(0, 4, 3), (4, 5, 4), (5, 8, 3)]);
        let runs = levels_of(&["של\nום"], Some(false), true).element_runs;
        assert!(runs.is_none_or(|runs| runs[0] == vec![(0, 9, 0)]));
    }

    #[test]
    fn plaintext_takes_the_direction_from_the_text() {
        assert!(runs_of(&["שלום world"], None).base_rtl);
        assert!(!runs_of(&["world שלום"], None).base_rtl);
        // an explicit direction wins
        assert!(runs_of(&["world"], Some(true)).base_rtl);
    }
}
