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

/// The embedding levels of the content of a paragraph.
#[derive(Debug, Default)]
pub struct ResolvedLevels {
    /// Whether the (first) paragraph is right-to-left.
    pub base_rtl: bool,
    /// For every element: runs `(start, end, level)` of bytes of its text (`0..0` for elements
    /// that are not text runs). `None` if all of the content is left-to-right.
    pub element_runs: Option<Vec<Vec<(usize, usize, u8)>>>,
}

/// Runs the bidi algorithm on the content of a paragraph made of `elements`. `base_rtl` is the
/// base direction, or `None` to determine it from the text (`unicode-bidi: plaintext`). If
/// `bidi_override`, all of the text that is not isolated runs in the base direction, whatever its
/// characters are.
pub fn resolve_levels(
    elements: &[Entity],
    text_runs: &impl GenericReadStorage<Component = TextRun>,
    base_rtl: Option<bool>,
    bidi_override: bool,
) -> ResolvedLevels {
    // The override is a control character at the start of the text. It ends with the paragraph of the
    // algorithm, so there is another one behind every forced line break in the text.
    let control = match base_rtl {
        Some(rtl) if bidi_override => if rtl { "\u{202E}" } else { "\u{202D}" },
        _ => "",
    };
    let mut text = String::from(control);
    let mut starts = Vec::with_capacity(elements.len() + 1);
    for &element in elements {
        starts.push(text.len());
        match text_runs.get(element) {
            Some(run) if control.is_empty() => text.push_str(&run.text),
            Some(run) => {
                for character in run.text.chars() {
                    text.push(character);
                    if unicode_bidi::bidi_class(character) == unicode_bidi::BidiClass::B {
                        text.push_str(control);
                    }
                }
            }
            None => text.push('\u{FFFC}'),
        }
    }
    starts.push(text.len());

    let default_level = base_rtl.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() });
    let info = BidiInfo::new(&text, default_level);
    let base_rtl = info
        .paragraphs
        .first()
        .map_or(base_rtl == Some(true), |paragraph| paragraph.level.is_rtl());
    // (the ends of a right-to-left inline box are the other way around, whatever its text is)
    let has_rtl_box = || {
        elements.iter().any(|&element| {
            text_runs.get(element).and_then(|run| run.inline_edge).is_some_and(|edge| edge.is_rtl())
        })
    };
    if !info.has_rtl() && !has_rtl_box() {
        return ResolvedLevels {
            base_rtl,
            element_runs: None,
        };
    }

    let element_runs = elements
        .iter()
        .enumerate()
        .map(|(index, &element)| {
            let (start, end) = (starts[index], starts[index + 1]);
            if text_runs.get(element).is_none() {
                return vec![(0, 0, info.levels[start].number())];
            }
            let mut runs: Vec<(usize, usize, u8)> = Vec::new();
            // (the characters of the run, without the control characters that were put into it)
            let mut offset = 0;
            let mut at = start;
            while at < end {
                let character = text[at..].chars().next().expect("a character in front of the end");
                let level = info.levels[at].number();
                match runs.last_mut() {
                    Some(run) if run.2 == level => run.1 = offset,
                    _ => runs.push((offset, offset, level)),
                }
                offset += character.len_utf8();
                at += character.len_utf8();
                if !control.is_empty() && unicode_bidi::bidi_class(character) == unicode_bidi::BidiClass::B {
                    at += control.len();
                }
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
        let mut world = World::new();
        world.register::<TextRun>();
        let elements: Vec<Entity> = texts
            .iter()
            .map(|text| {
                world
                    .create_entity()
                    .with(TextRun {
                        text: text.to_string(),
                        ..Default::default()
                    })
                    .build()
            })
            .collect();
        let storage = world.read_storage::<TextRun>();
        resolve_levels(&elements, &storage, base_rtl, bidi_override)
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
