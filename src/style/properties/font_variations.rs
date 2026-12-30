//! The properties that choose an instance of a variable font next to `font-weight` and
//! `font-style`: `font-stretch` (which CSS Fonts 4 calls `font-width`), `font-optical-sizing` and
//! `font-variation-settings`.
//! https://www.w3.org/TR/css-fonts-4/#font-variation-props
//!
//! They are inherited and kept in the computed font; what they do to the axes of a font is
//! decided when the font is matched (`layout::text::font_matching`).

use cssparser::{ParseError, Parser, Token, match_ignore_ascii_case};
use umbruch_derive::PropertyValue;

use super::calc;
use super::computed::FontSizes;
use super::font_features::Tag;
use super::specified::PropertyValue;
use crate::style::parse::StyleParseError;

/// A finite number that can be a part of the key of a cache: it is compared and hashed by its
/// bits, and there is one zero.
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct AxisValue(u32);

impl AxisValue {
    pub fn new(value: f32) -> Self {
        // (`-0.0 + 0.0` is `0.0`)
        AxisValue((value + 0.0).to_bits())
    }

    pub fn get(self) -> f32 {
        f32::from_bits(self.0)
    }
}

impl std::fmt::Debug for AxisValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}

/// https://www.w3.org/TR/css-fonts-4/#font-width-prop: the width of the glyphs in percent of the
/// normal width, which is also the computed value of the keywords.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct FontStretch(AxisValue);

impl FontStretch {
    pub const NORMAL_PERCENT: f32 = 100.0;

    pub fn percent(self) -> f32 {
        self.0.get()
    }

    /// The width that a keyword stands for. The `font` shorthand takes only the keywords.
    pub fn from_keyword(keyword: &str) -> Option<Self> {
        let percent = match_ignore_ascii_case! { keyword,
            "ultra-condensed" => 50.0,
            "extra-condensed" => 62.5,
            "condensed" => 75.0,
            "semi-condensed" => 87.5,
            "normal" => Self::NORMAL_PERCENT,
            "semi-expanded" => 112.5,
            "expanded" => 125.0,
            "extra-expanded" => 150.0,
            "ultra-expanded" => 200.0,
            _ => return None,
        };
        Some(FontStretch(AxisValue::new(percent)))
    }
}

impl Default for FontStretch {
    fn default() -> Self {
        FontStretch(AxisValue::new(Self::NORMAL_PERCENT))
    }
}

impl<'i> PropertyValue<'i> for FontStretch {
    type Error = StyleParseError;

    fn from_css_property_value(input: &mut Parser<'i>) -> Result<Self, ParseError<Self::Error>> {
        let invalid = || ParseError::custom(StyleParseError::InvalidValue);
        // (a calculation with percentages, not with numbers)
        if let Ok(value) = input.try_parse(|input| {
            calc::parse(input, calc::Expected::NumberOrPercentage, calc::Range::NonNegative)
        }) {
            if !value.contains_percentage() {
                return Err(invalid());
            }
            // Relative lengths (`calc(sign(1rem - 1px) * 100%)`) are relative to the initial font, which
            // is right for the descriptor of `@font-face`.
            // TODO: in the property they are relative to the font of the element, which is not known yet
            return Ok(FontStretch(AxisValue::new(value.to_number(FontSizes::initial()) * 100.0)));
        }
        match input.next()?.clone() {
            Token::Percentage { unit_value, .. } if unit_value >= 0.0 => {
                Ok(FontStretch(AxisValue::new(unit_value * 100.0)))
            }
            Token::Ident(ident) => FontStretch::from_keyword(&ident).ok_or_else(invalid),
            _ => Err(invalid()),
        }
    }
}

/// https://www.w3.org/TR/css-fonts-4/#font-optical-sizing-def: whether the `opsz` axis of a font
/// follows the font size.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Hash, PropertyValue)]
pub enum FontOpticalSizing {
    #[default]
    Auto,
    None,
}

/// https://www.w3.org/TR/css-fonts-4/#font-variation-settings-def: `normal` (no settings) or
/// values for axes of the font, which override what the other properties set them to.
///
/// The settings are sorted by the tag, each of which is there once (the last one of the
/// declaration counts), so that declarations that mean the same are equal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct FontVariationSettings(Vec<(Tag, AxisValue)>);

impl FontVariationSettings {
    pub fn iter(&self) -> impl Iterator<Item = (Tag, f32)> {
        self.0.iter().map(|(tag, value)| (*tag, value.get()))
    }

    fn set(&mut self, tag: Tag, value: f32) {
        let value = AxisValue::new(value);
        match self.0.binary_search_by_key(&tag, |(tag, _)| *tag) {
            Ok(index) => self.0[index].1 = value,
            Err(index) => self.0.insert(index, (tag, value)),
        }
    }
}

impl<'i> PropertyValue<'i> for FontVariationSettings {
    type Error = StyleParseError;

    fn from_css_property_value(input: &mut Parser<'i>) -> Result<Self, ParseError<Self::Error>> {
        let mut settings = Self::default();
        if input.try_parse(|input| input.expect_ident_matching("normal")).is_ok() {
            return Ok(settings);
        }
        loop {
            let name = input.expect_string()?.clone();
            let tag = Tag::try_from(name.as_bytes())
                .ok()
                .filter(|tag| tag.iter().all(|b| (0x20..=0x7e).contains(b)))
                .ok_or_else(|| ParseError::custom(StyleParseError::InvalidValue))?;
            let value = match calc::parse_number(input, calc::Expected::Number) {
                Ok(value) => value,
                Err(_) => input.expect_number()?,
            };
            settings.set(tag, value);
            if input.try_parse(Parser::expect_comma).is_err() {
                return Ok(settings);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse<T: for<'i> PropertyValue<'i>>(css: &str) -> Option<T> {
        let mut parser = Parser::new(css);
        let value = T::from_css_property_value(&mut parser).ok()?;
        parser.is_exhausted().then_some(value)
    }

    #[test]
    fn widths_are_keywords_or_percentages() {
        let percent = |css: &str| parse::<FontStretch>(css).map(FontStretch::percent);
        assert_eq!(percent("normal"), Some(100.0));
        assert_eq!(percent("Semi-Condensed"), Some(87.5));
        assert_eq!(percent("ultra-expanded"), Some(200.0));
        assert_eq!(percent("80%"), Some(80.0));
        assert_eq!(percent("0%"), Some(0.0));
        assert_eq!(percent("calc(50% + 25%)"), Some(75.0));
        assert_eq!(percent("calc(sign(1rem - 1px) * 80%)"), Some(80.0));
        for invalid in ["-10%", "100", "calc(1)", "narrow", "10px", "normal condensed"] {
            assert_eq!(percent(invalid), None, "{invalid}");
        }
        // a keyword and its percentage are one value
        assert_eq!(parse::<FontStretch>("condensed"), parse::<FontStretch>("75%"));
    }

    #[test]
    fn variation_settings_are_tags_with_numbers() {
        let settings = |css: &str| {
            parse::<FontVariationSettings>(css).map(|settings| {
                settings.iter().map(|(tag, value)| (String::from_utf8(tag.to_vec()).unwrap(), value)).collect::<Vec<_>>()
            })
        };
        assert_eq!(settings("normal"), Some(vec![]));
        assert_eq!(settings("'wght' 650.5"), Some(vec![("wght".to_owned(), 650.5)]));
        assert_eq!(settings("'slnt' calc(-2 * 5)"), Some(vec![("slnt".to_owned(), -10.0)]));
        // the last value of a tag counts, and the order does not matter
        assert_eq!(
            settings("'wght' 100, 'GRAD' -3, 'wght' 200"),
            Some(vec![("GRAD".to_owned(), -3.0), ("wght".to_owned(), 200.0)])
        );
        for invalid in ["'wght'", "wght 100", "'wgt' 100", "'wghtx' 100", "'wgh\u{e9}' 1", "'wght' 1%", "'wght' 1,", "'wght' on", ""] {
            assert_eq!(settings(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn equal_values_have_equal_keys() {
        assert_eq!(AxisValue::new(-0.0), AxisValue::new(0.0));
        assert_ne!(AxisValue::new(1.0), AxisValue::new(-1.0));
    }
}
