//! Which segment breaks (the line feeds of the source) are removed instead of becoming a space.
//!
//! CSS Text 3 leaves the rules to the implementation. These are the ones of its earlier drafts, which
//! the web platform tests are made for: a break between Chinese, Japanese or Yi characters is no
//! word separator. They are conservative elsewhere, since a space that is lost joins two words.
//!
//! https://www.w3.org/TR/css-text-3/#line-break-transform

use crate::style::properties::computed::Language;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeEmoji, UnicodeGeneralCategory};
use unicode_script::{Script, UnicodeScript};

const ZERO_WIDTH_SPACE: char = '\u{200B}';
const IDEOGRAPHIC_SPACE: char = '\u{3000}';
/// A dash in Japanese, although it is a mathematical symbol for Unicode.
const FULLWIDTH_TILDE: char = '\u{FF5E}';

/// Whether a segment break (with the white space around it) between the characters `before` and
/// `after` is removed, in text of the language `lang`. `None` is something that is not text.
pub fn is_removed(before: Option<char>, after: Option<char>, lang: &Language) -> bool {
    if before == Some(ZERO_WIDTH_SPACE) || after == Some(ZERO_WIDTH_SPACE) {
        return true;
    }
    let (Some(before), Some(after)) = (before, after) else { return false };
    let either = |one: fn(char) -> bool, other: fn(char) -> bool| {
        one(before) && other(after) || other(before) && one(after)
    };
    if is_cjk(before) && is_cjk(after) {
        return true;
    }
    // Full-width punctuation has its space in it. (In text of another language it can be a
    // character that the text is about.)
    let without_spaces = is_written_without_spaces(lang);
    if without_spaces.unwrap_or(true) && either(is_cjk_punctuation, |ch| !is_hangul(ch)) {
        return true;
    }
    without_spaces == Some(true) && either(is_ambiguous, is_cjk)
}

/// Whether a character does not count as the one next to a segment break: it belongs to the
/// character in front of it, or cannot be seen.
pub fn is_ignorable(ch: char) -> bool {
    match ch {
        ZERO_WIDTH_SPACE => false,
        '\u{00AD}' => true,
        _ if ch.is_ascii() => false,
        _ => {
            super::is_invisible_formatting(ch)
                || matches!(ch.general_category(), GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark)
        }
    }
}

/// Whether a segment break next to the character can be removed, depending on what is on the other
/// side of it.
pub fn matters(ch: char) -> bool {
    ch == ZERO_WIDTH_SPACE || contains(&WIDE, ch) || is_ambiguous(ch)
}

/// Whether text of the language separates words without spaces (Chinese, Japanese and Yi), if the
/// language is known. A script subtag decides over the language.
fn is_written_without_spaces(lang: &Language) -> Option<bool> {
    let primary = lang.primary()?;
    Some(match lang.script() {
        Some(script) => matches!(
            script,
            "hans" | "hant" | "hani" | "hanb" | "bopo" | "jpan" | "hrkt" | "hira" | "kana" | "yiii"
        ),
        None => matches!(primary, "ja" | "ii" | "zh" | "yue" | "cmn" | "wuu" | "gan" | "hsn" | "hak" | "nan" | "lzh"),
    })
}

fn is_hangul(ch: char) -> bool {
    ch.script() == Script::Hangul
}

/// A wide, full-width or half-width character of a script that has no spaces between words. Amounts
/// of money (`₩` is half-width) and emoji are set apart like words.
fn is_cjk(ch: char) -> bool {
    contains(&WIDE, ch) && !is_hangul(ch) && ch.general_category() != GeneralCategory::CurrencySymbol && !is_emoji(ch)
}

fn is_cjk_punctuation(ch: char) -> bool {
    contains(&WIDE, ch)
        && (matches!(ch, IDEOGRAPHIC_SPACE | FULLWIDTH_TILDE)
            || ch.general_category_group() == GeneralCategoryGroup::Punctuation)
}

/// Punctuation and symbols that Chinese and Japanese text shares with other text, like `“`.
fn is_ambiguous(ch: char) -> bool {
    contains(&AMBIGUOUS, ch) || is_emoji(ch)
}

fn is_emoji(ch: char) -> bool {
    !ch.is_ascii() && ch.is_emoji_char() && ch.general_category() == GeneralCategory::OtherSymbol
}

fn contains(ranges: &[(u32, u32)], ch: char) -> bool {
    let ch = ch as u32;
    let after = ranges.partition_point(|&(start, _)| start <= ch);
    after > 0 && ch <= ranges[after - 1].1
}

/// The characters whose East_Asian_Width is W, F or H (Unicode 15.1). Ranges go on over characters
/// that are not assigned.
#[rustfmt::skip]
const WIDE: [(u32, u32); 81] = [
    (0x1100, 0x115F), (0x20A9, 0x20A9), (0x231A, 0x231B), (0x2329, 0x232A), (0x23E9, 0x23EC), (0x23F0, 0x23F0),
    (0x23F3, 0x23F3), (0x25FD, 0x25FE), (0x2614, 0x2615), (0x2648, 0x2653), (0x267F, 0x267F), (0x2693, 0x2693),
    (0x26A1, 0x26A1), (0x26AA, 0x26AB), (0x26BD, 0x26BE), (0x26C4, 0x26C5), (0x26CE, 0x26CE), (0x26D4, 0x26D4),
    (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5), (0x26FA, 0x26FA), (0x26FD, 0x26FD), (0x2705, 0x2705),
    (0x270A, 0x270B), (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E), (0x2753, 0x2755), (0x2757, 0x2757),
    (0x2795, 0x2797), (0x27B0, 0x27B0), (0x27BF, 0x27BF), (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55),
    (0x2E80, 0x303E), (0x3041, 0x3247), (0x3250, 0x4DBF), (0x4E00, 0xA4C6), (0xA960, 0xA97C), (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF), (0xFE10, 0xFE19), (0xFE30, 0xFE6B), (0xFF01, 0xFFEE), (0x16FE0, 0x1B2FB), (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF), (0x1F18E, 0x1F18E), (0x1F191, 0x1F19A), (0x1F200, 0x1F320), (0x1F32D, 0x1F335), (0x1F337,
    0x1F37C), (0x1F37E, 0x1F393), (0x1F3A0, 0x1F3CA), (0x1F3CF, 0x1F3D3), (0x1F3E0, 0x1F3F0), (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440), (0x1F442, 0x1F4FC), (0x1F4FF, 0x1F53D), (0x1F54B, 0x1F54E), (0x1F550,
    0x1F567), (0x1F57A, 0x1F57A), (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4), (0x1F5FB, 0x1F64F), (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC), (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6DF), (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0,
    0x1F7F0), (0x1F90C, 0x1F93A), (0x1F93C, 0x1F945), (0x1F947, 0x1F9FF), (0x1FA70, 0x1FAF8), (0x20000, 0x3FFFD),
];

/// The punctuation and symbols (but no currency symbols) whose East_Asian_Width is A.
#[rustfmt::skip]
const AMBIGUOUS: [(u32, u32); 111] = [
    (0xA1, 0xA1), (0xA7, 0xA8), (0xAE, 0xAE), (0xB0, 0xB1), (0xB4, 0xB4), (0xB6, 0xB8), (0xBF, 0xBF), (0xD7, 0xD7),
    (0xF7, 0xF7), (0x2C4, 0x2C4), (0x2D8, 0x2DB), (0x2DD, 0x2DD), (0x2DF, 0x2DF), (0x2010, 0x2010), (0x2013,
    0x2016), (0x2018, 0x2019), (0x201C, 0x201D), (0x2020, 0x2022), (0x2024, 0x2027), (0x2030, 0x2030), (0x2032,
    0x2033), (0x2035, 0x2035), (0x203B, 0x203B), (0x203E, 0x203E), (0x2103, 0x2103), (0x2105, 0x2105), (0x2109,
    0x2109), (0x2116, 0x2116), (0x2121, 0x2122), (0x2190, 0x2199), (0x21B8, 0x21B9), (0x21D2, 0x21D2), (0x21D4,
    0x21D4), (0x21E7, 0x21E7), (0x2200, 0x2200), (0x2202, 0x2203), (0x2207, 0x2208), (0x220B, 0x220B), (0x220F,
    0x220F), (0x2211, 0x2211), (0x2215, 0x2215), (0x221A, 0x221A), (0x221D, 0x2220), (0x2223, 0x2223), (0x2225,
    0x2225), (0x2227, 0x222C), (0x222E, 0x222E), (0x2234, 0x2237), (0x223C, 0x223D), (0x2248, 0x2248), (0x224C,
    0x224C), (0x2252, 0x2252), (0x2260, 0x2261), (0x2264, 0x2267), (0x226A, 0x226B), (0x226E, 0x226F), (0x2282,
    0x2283), (0x2286, 0x2287), (0x2295, 0x2295), (0x2299, 0x2299), (0x22A5, 0x22A5), (0x22BF, 0x22BF), (0x2312,
    0x2312), (0x249C, 0x24E9), (0x2500, 0x254B), (0x2550, 0x2573), (0x2580, 0x258F), (0x2592, 0x2595), (0x25A0,
    0x25A1), (0x25A3, 0x25A9), (0x25B2, 0x25B3), (0x25B6, 0x25B7), (0x25BC, 0x25BD), (0x25C0, 0x25C1), (0x25C6,
    0x25C8), (0x25CB, 0x25CB), (0x25CE, 0x25D1), (0x25E2, 0x25E5), (0x25EF, 0x25EF), (0x2605, 0x2606), (0x2609,
    0x2609), (0x260E, 0x260F), (0x261C, 0x261C), (0x261E, 0x261E), (0x2640, 0x2640), (0x2642, 0x2642), (0x2660,
    0x2661), (0x2663, 0x2665), (0x2667, 0x266A), (0x266C, 0x266D), (0x266F, 0x266F), (0x269E, 0x269F), (0x26BF,
    0x26BF), (0x26C6, 0x26CD), (0x26CF, 0x26D3), (0x26D5, 0x26E1), (0x26E3, 0x26E3), (0x26E8, 0x26E9), (0x26EB,
    0x26F1), (0x26F4, 0x26F4), (0x26F6, 0x26F9), (0x26FB, 0x26FC), (0x26FE, 0x26FF), (0x273D, 0x273D), (0x2B56,
    0x2B59), (0xFFFD, 0xFFFD), (0x1F110, 0x1F12D), (0x1F130, 0x1F169), (0x1F170, 0x1F18D), (0x1F18F, 0x1F190),
    (0x1F19B, 0x1F1AC),
];

#[cfg(test)]
mod test {
    use super::*;

    fn removed(before: char, after: char, lang: &str) -> bool {
        let lang = Language::from_tag(lang);
        let one_way = is_removed(Some(before), Some(after), &lang);
        assert_eq!(one_way, is_removed(Some(after), Some(before), &lang), "{before} {after}");
        one_way
    }

    #[test]
    fn breaks_between_characters_without_word_separators_are_removed() {
        for lang in ["", "en", "ja"] {
            for (before, after) in [('中', '文'), ('ア', 'ﾃ'), ('Ａ', '中'), ('。', '中'), ('a', '\u{200B}')] {
                assert!(removed(before, after, lang), "{before} {after} {lang}");
            }
            for (before, after) in [('a', 'b'), ('中', 'a'), ('中', '한'), ('한', '글'), ('。', '한'), ('は', '₩'), ('は', '€'), ('a', '“')] {
                assert!(!removed(before, after, lang), "{before} {after} {lang}");
            }
        }
        assert!(!is_removed(Some('中'), None, &Language::UNKNOWN));
    }

    #[test]
    fn the_language_decides_about_punctuation() {
        for (lang, punctuation, ambiguous) in
            [("ja", true, true), ("zh-TW", true, true), ("ain-Kana", true, true), ("", true, false), ("en", false, false), ("ja-Latn", false, false)]
        {
            assert_eq!(removed('、', 'E', lang), punctuation, "{lang}");
            assert_eq!(removed('“', 'ア', lang), ambiguous, "{lang}");
            assert_eq!(removed('😀', '日', lang), ambiguous, "{lang}");
        }
    }

    #[test]
    fn the_tables_are_sorted() {
        for table in [&WIDE[..], &AMBIGUOUS[..]] {
            assert!(table.iter().all(|range| range.0 <= range.1));
            assert!(table.windows(2).all(|pair| pair[0].1 < pair[1].0));
        }
    }
}
