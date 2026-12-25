//! `text-autospace`: the space between ideographs and the letters and digits of other scripts.
//!
//! The space is no character. It belongs to the ideograph, as an [`Autospace`], and is added to the
//! advances where a paragraph is measured and where its lines are drawn. A line that breaks there does
//! not have it.
//!
//! https://drafts.csswg.org/css-text-4/#text-autospace-property

use super::font::Fixed;
use super::segment_break::is_east_asian;
use crate::layout::components::{TextFace, TextRun};
use crate::style::properties::specified::TextAutospace;
use specs::Entity;
use specs::storage::GenericReadStorage;
use std::sync::Arc;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// The `text-autospace` and `text-autospace-size` of an element.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Spacing {
    pub alpha: bool,
    pub numeric: bool,
    /// The width of the space in pixels.
    pub width: f32,
}

impl Spacing {
    /// `ic` is the advance of an ideograph in the font of the element, as a fraction of the em.
    pub fn new(value: TextAutospace, size: f32, font_size: f32, ic: f32) -> Spacing {
        Spacing { alpha: value.ideograph_alpha, numeric: value.ideograph_numeric, width: size * ic * font_size }
    }

    fn is_active(&self) -> bool {
        (self.alpha || self.numeric) && self.width > 0.0
    }

    /// The width of the space between an ideograph and a character of the class `other`.
    fn beside(&self, other: Class) -> f32 {
        match other {
            Class::Letter if self.alpha => self.width,
            Class::Digit if self.numeric => self.width,
            _ => 0.0,
        }
    }
}

/// The elements around a text from its block container to its parent, each with its box (one with
/// `display: contents` has none) and its spacing.
pub type Ancestors = Arc<[(Option<Entity>, Spacing)]>;

/// The spacing of the innermost element that contains two texts, which decides about the space
/// between them. `None` for the ancestors of a text says that all of them have its own spacing.
fn common_spacing(a: (&Spacing, Option<&Ancestors>), b: (&Spacing, Option<&Ancestors>)) -> Spacing {
    let (Some(first), Some(second)) = (a.1, b.1) else {
        return if a.1.is_none() { *a.0 } else { *b.0 };
    };
    first.iter().zip(second.iter()).take_while(|(a, b)| a == b).last().map_or(*a.0, |(common, _)| common.1)
}

/// The space on one side of an ideograph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Autospace {
    /// The ideograph: the index of its element, and its range of bytes in the text of that.
    pub element: usize,
    pub start: usize,
    pub end: usize,
    /// In the em of the font of the ideograph.
    pub width: Fixed,
    /// Whether it is at the right of the ideograph on the line, not at the left.
    pub right: bool,
    /// Whether it is behind the ideograph in logical order, not in front of it.
    pub behind: bool,
    /// Where the text next to the space starts (the element and the byte offset): a line that does
    /// not have that text does not have the space.
    pub neighbour: (usize, usize),
}

impl Autospace {
    /// Whether the space is on the line between two places that has the ideograph.
    pub fn is_on_line(&self, from: (usize, usize), to: (usize, usize)) -> bool {
        if self.behind { self.neighbour < to } else { self.neighbour >= from }
    }
}

/// The classes of characters of
/// https://drafts.csswg.org/css-text-4/#text-spacing-classes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Ideograph,
    Letter,
    Digit,
    Other,
    /// The end of a line.
    Break,
}

/// Whether a character is an ideograph. Punctuation is none: the draft only says that for the kana
/// block, but the punctuation that Chinese and Japanese share with others (`。`) has the Han script
/// extension too, and brings its own space.
fn is_ideograph(ch: char) -> bool {
    if (ch as u32) < 0x2E80 {
        // (what Han shares with other scripts there is punctuation)
        return false;
    }
    let is_kana_or_stroke = matches!(ch, '\u{3041}'..='\u{30FF}' | '\u{31C0}'..='\u{31EF}' | '\u{31F0}'..='\u{31FF}');
    let is_han = || {
        let scripts = ch.script_extension();
        ch.script() == Script::Han || !scripts.is_common() && !scripts.is_inherited() && scripts.contains_script(Script::Han)
    };
    (is_kana_or_stroke || is_han()) && ch.general_category_group() != GeneralCategoryGroup::Punctuation
}

fn class_of(ch: char, is_upright: impl Fn(char) -> bool) -> Class {
    if ch.is_ascii() {
        return match ch {
            _ if is_upright(ch) => Class::Other,
            'a'..='z' | 'A'..='Z' => Class::Letter,
            '0'..='9' => Class::Digit,
            _ => Class::Other,
        };
    }
    if is_ideograph(ch) {
        return Class::Ideograph;
    }
    // (half-width characters are not wide; the letters among them are half-width kana and Hangul)
    let is_wide = || is_east_asian(ch) && !matches!(ch, '\u{FF61}'..='\u{FFDC}');
    match ch.general_category_group() {
        GeneralCategoryGroup::Letter | GeneralCategoryGroup::Mark if !is_wide() && !is_upright(ch) => Class::Letter,
        // (the only wide digits are the full-width ones)
        _ if ch.general_category() == GeneralCategory::DecimalNumber && !is_wide() && !is_upright(ch) => Class::Digit,
        _ => Class::Other,
    }
}

/// A typographic character unit of a paragraph, or something else that is on the line.
#[derive(Debug, Clone, Copy)]
struct Unit {
    class: Class,
    level: u8,
    /// Where it is: the element, and the range of its text there. (A letter with its marks can go
    /// on in the next element: this is the first part.)
    first: (usize, usize, usize),
    last: (usize, usize, usize),
}

/// Appends the units of `text`, which is the element `element`, to `units`. `is_apart` says whether
/// something that is not in the text any more was in front of a byte.
fn push_units(
    units: &mut Vec<Unit>,
    element: usize,
    text: &str,
    face: &TextFace,
    level: impl Fn(usize) -> u8,
    is_apart: impl Fn(usize) -> bool,
) {
    let is_upright =
        |ch| face.fallback.orientation.is_some_and(|orientation| crate::layout::writing_mode::is_upright(ch, orientation));
    for (start, cluster) in text.grapheme_indices(true) {
        let place = (element, start, start + cluster.len());
        let Some(base) = cluster.chars().next() else { continue };
        if is_apart(start) {
            units.push(Unit { class: Class::Other, level: level(start), first: place, last: place });
        } else if start == 0
            && base.general_category_group() == GeneralCategoryGroup::Mark
            && let Some(previous) = units.last_mut().filter(|unit| !matches!(unit.class, Class::Other | Class::Break))
        {
            // marks that are in another element than their letter
            previous.last = place;
            continue;
        }
        let class = if matches!(base, '\n' | '\r' | '\u{2029}') { Class::Break } else { class_of(base, is_upright) };
        units.push(Unit { class, level: level(start), first: place, last: place });
    }
}

/// The spaces between `units`: `spacing` says which one is between two elements, and `font_size` is
/// the one of an element.
fn between(units: &[Unit], spacing: impl Fn(usize, usize) -> Spacing, font_size: impl Fn(usize) -> f32) -> Vec<Autospace> {
    let mut spaces = Vec::new();
    let mut order = Vec::new();
    let mut lines = 0;
    // (the bidi algorithm reorders the text between two forced breaks)
    for line in units.split_inclusive(|unit| unit.class == Class::Break) {
        let first = lines;
        lines += line.len();
        let mut push = |left: usize, right: usize| {
            let has_space = |class: Class| matches!(class, Class::Letter | Class::Digit);
            let (own, other) = match (line[left].class, line[right].class) {
                (Class::Ideograph, other) if has_space(other) => (left, right),
                (other, Class::Ideograph) if has_space(other) => (right, left),
                _ => return,
            };
            let behind = other > own;
            let host = if behind { line[own].last } else { line[own].first };
            let beside = if behind { line[other].first } else { line[other].last };
            let width = spacing(host.0, beside.0).beside(line[other].class);
            let font_size = font_size(host.0);
            if width <= 0.0 || font_size <= 0.0 {
                return;
            }
            // the text next to the ideograph in logical order, where a line can break
            let next = &units[if behind { first + own + 1 } else { first + own - 1 }];
            spaces.push(Autospace {
                element: host.0,
                start: host.1,
                end: host.2,
                width: Fixed::from_units(f64::from(width) * 1000.0 / f64::from(font_size)),
                right: own == left,
                behind,
                neighbour: (next.first.0, next.first.1),
            });
        };
        if line.iter().all(|unit| unit.level == line[0].level) {
            let rtl = line[0].level % 2 == 1;
            for index in 1..line.len() {
                if rtl { push(index, index - 1) } else { push(index - 1, index) }
            }
        } else {
            crate::layout::bidi::visual_order_into(line.len(), |index| line[index].level, &mut order);
            for pair in order.windows(2) {
                push(pair[0], pair[1]);
            }
        }
    }
    spaces.sort_by_key(|space| (space.element, space.start, space.behind));
    spaces
}

/// The spaces of a paragraph made of `elements`, sorted by their place. `levels` gives the bidi level
/// runs of the text of an element, and `is_forced_break` says which elements are a `<br>`.
pub fn in_paragraph<'l>(
    elements: &[Entity],
    text_runs: &impl GenericReadStorage<Component = TextRun>,
    levels: impl Fn(usize) -> &'l [(usize, usize, u8)],
    is_forced_break: impl Fn(Entity) -> bool,
) -> Vec<Autospace> {
    let runs = || elements.iter().filter_map(|&element| text_runs.get(element));
    if !runs().any(|run| !run.text.is_ascii() && run.text.chars().any(is_ideograph)) {
        return vec![];
    }
    let is_active = |run: &TextRun| {
        run.face.fallback.autospace.is_active()
            || run.autospace_ancestors.iter().flat_map(|ancestors| ancestors.iter()).any(|(_, spacing)| spacing.is_active())
    };
    if !runs().any(is_active) {
        return vec![];
    }
    let mut units = Vec::new();
    for (index, &element) in elements.iter().enumerate() {
        let place = (index, 0, 0);
        let level_at = |at: usize| levels(index).iter().find(|&&(start, end, _)| start <= at && at < end).map_or(0, |run| run.2);
        match text_runs.get(element) {
            Some(run) if run.bidi_control => {}
            Some(run) if run.leader.is_none() && run.inline_edge.is_none() => push_units(
                &mut units,
                index,
                &run.text,
                &run.face,
                level_at,
                // (soft hyphens)
                |at| run.manual_hyphen_points.contains(&at),
            ),
            _ => {
                let level = levels(index).first().map_or(0, |run| run.2);
                units.push(Unit { class: Class::Other, level, first: place, last: place });
            }
        }
        if is_forced_break(element) {
            units.push(Unit { class: Class::Break, level: 0, first: place, last: place });
        }
    }
    let run_of = |index: usize| text_runs.get(elements[index]).expect("only text has spaces");
    between(
        &units,
        |a, b| {
            let (first, second) = (run_of(a), run_of(b));
            if a == b {
                return first.face.fallback.autospace;
            }
            common_spacing(
                (&first.face.fallback.autospace, first.autospace_ancestors.as_ref()),
                (&second.face.fallback.autospace, second.autospace_ancestors.as_ref()),
            )
        },
        |index| run_of(index).face.font_size.to_px(),
    )
}

/// The spaces of a text that is set on one line in one go, with the bidi level of every byte.
pub fn in_text(text: &str, face: &TextFace, level: impl Fn(usize) -> u8) -> Vec<Autospace> {
    let spacing = face.fallback.autospace;
    if !spacing.is_active() || text.is_ascii() || !text.chars().any(is_ideograph) {
        return vec![];
    }
    let mut units = Vec::new();
    push_units(&mut units, 0, text, face, level, |_| false);
    between(&units, |_, _| spacing, |_| face.font_size.to_px())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(ch: char) -> Class {
        class_of(ch, |_| false)
    }

    #[test]
    fn characters_have_the_classes_of_the_draft() {
        for ch in ['国', 'あ', 'ア', 'ー', 'ㇰ', '㇀', '々', '〇', '\u{20000}'] {
            assert_eq!(class(ch), Class::Ideograph, "{ch}");
        }
        for ch in ['A', 'é', 'я', 'א', 'ب', '\u{301}'] {
            assert_eq!(class(ch), Class::Letter, "{ch}");
        }
        for ch in ['1', '٣'] {
            assert_eq!(class(ch), Class::Digit, "{ch}");
        }
        // punctuation, spaces, wide letters that are no ideographs, and full-width forms
        for ch in ['。', '「', '・', '·', '“', '!', ' ', '\u{3000}', '\u{200B}', '한', 'ㄅ', 'Ａ', '１', '①', '$'] {
            assert_eq!(class(ch), Class::Other, "{ch}");
        }
    }

    #[test]
    fn upright_letters_and_digits_have_no_space() {
        assert_eq!(class_of('A', |_| true), Class::Other);
        assert_eq!(class_of('1', |_| true), Class::Other);
        assert_eq!(class_of('国', |_| true), Class::Ideograph);
    }

    /// The spaces of a text whose levels are `levels` (one digit for every character), as the
    /// ideograph with `|` where the space is on the line.
    fn spaces(text: &str, levels: &str) -> Vec<String> {
        let mut face = TextFace { font_size: crate::style::properties::computed::PixelLength(16.0), ..Default::default() };
        face.fallback.autospace = Spacing { alpha: true, numeric: true, width: 2.0 };
        let at: Vec<(usize, u8)> =
            text.char_indices().map(|(at, _)| at).zip(levels.bytes().map(|level| level - b'0')).collect();
        in_text(text, &face, |byte| at.iter().find(|&&(at, _)| at == byte).unwrap().1)
            .into_iter()
            .map(|space| {
                assert_eq!(space.width, Fixed::from_units(125.0));
                let ideograph = &text[space.start..space.end];
                if space.right { format!("{ideograph}|") } else { format!("|{ideograph}") }
            })
            .collect()
    }

    #[test]
    fn spaces_are_where_ideographs_meet_letters_and_digits() {
        assert_eq!(spaces("第3章のABC順", "000000000"), ["第|", "|章", "の|", "|順"]);
        assert_eq!(spaces("国。A 国“A”国", "0000000000"), Vec::<String>::new());
        assert_eq!(spaces("国\nA国", "0000"), ["|国"]);
    }

    #[test]
    fn spaces_are_found_in_visual_order() {
        // a right-to-left word, in a left-to-right and in a right-to-left paragraph
        assert_eq!(spaces("国אב字", "0110"), ["国|", "|字"]);
        assert_eq!(spaces("国אב字", "2112"), ["|国", "字|"]);
        // the symbol, not the word, is next to one of the ideographs
        assert_eq!(spaces("国אב♥字", "01110"), ["|字"]);
        assert_eq!(spaces("国♥אב字", "01110"), ["国|"]);
        // text that is forced to run from right to left
        assert_eq!(spaces("国A", "11"), ["|国"]);
    }

    #[test]
    fn the_innermost_common_element_decides() {
        let spacing = |width| Spacing { alpha: true, numeric: true, width };
        let (outer, inner) = (spacing(1.0), spacing(2.0));
        let ancestors = |list: &[Spacing]| -> Ancestors { list.iter().map(|&spacing| (None, spacing)).collect() };
        // `<p>国<b>A</b></p>`, both ways
        let nested = ancestors(&[outer, inner]);
        assert_eq!(common_spacing((&outer, None), (&inner, Some(&nested))), outer);
        assert_eq!(common_spacing((&inner, Some(&nested)), (&outer, None)), outer);
        // two elements next to each other
        let other = ancestors(&[outer, spacing(3.0)]);
        assert_eq!(common_spacing((&inner, Some(&nested)), (&spacing(3.0), Some(&other))), outer);
    }

    #[test]
    fn a_line_without_the_neighbour_has_no_space() {
        let space = Autospace {
            element: 0,
            start: 3,
            end: 6,
            width: Fixed(1),
            right: true,
            behind: true,
            neighbour: (1, 0),
        };
        assert!(space.is_on_line((0, 0), (1, 1)));
        assert!(!space.is_on_line((0, 0), (1, 0)));
        assert!(!space.is_on_line((0, 0), (0, 6)));
        let space = Autospace { behind: false, neighbour: (0, 2), ..space };
        assert!(space.is_on_line((0, 2), (1, 0)));
        assert!(!space.is_on_line((0, 3), (1, 0)));
    }
}
