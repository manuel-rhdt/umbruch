//! A CSS `<color>` as it is specified: the colours that `cssparser_color` knows, and `device-cmyk()`.
//!
//! What a colour is painted with is a [`super::computed::PaintColor`], see [`super::color`].

use std::fmt;

use cssparser::color::serialize_color_alpha;
use cssparser::{ParseError, Parser, ToCss, Token};
use cssparser_color::{ColorFunction, Hsl, Hwb, Lab, Lch, Oklab, Oklch, RgbaLegacy};

/// A CSS `<color>`: the variants of [`cssparser_color::Color`], which has none for CMYK, and that one.
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum Color {
    CurrentColor,
    Rgba(RgbaLegacy),
    Hsl(Hsl),
    Hwb(Hwb),
    Lab(Lab),
    Lch(Lch),
    Oklab(Oklab),
    Oklch(Oklch),
    ColorFunction(ColorFunction),
    DeviceCmyk(DeviceCmyk),
}

/// A colour of `device-cmyk()`: amounts of ink from 0 to 1 (clamped). `None` is a missing component
/// (`none`), which paints as 0.
/// <https://drafts.csswg.org/css-color-5/#device-cmyk>
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct DeviceCmyk {
    /// Cyan, magenta, yellow and black.
    pub components: [Option<f32>; 4],
    pub alpha: Option<f32>,
}

impl From<cssparser_color::Color> for Color {
    fn from(color: cssparser_color::Color) -> Self {
        use cssparser_color::Color as Parsed;
        match color {
            Parsed::CurrentColor => Color::CurrentColor,
            Parsed::Rgba(c) => Color::Rgba(c),
            Parsed::Hsl(c) => Color::Hsl(c),
            Parsed::Hwb(c) => Color::Hwb(c),
            Parsed::Lab(c) => Color::Lab(c),
            Parsed::Lch(c) => Color::Lch(c),
            Parsed::Oklab(c) => Color::Oklab(c),
            Parsed::Oklch(c) => Color::Oklch(c),
            Parsed::ColorFunction(c) => Color::ColorFunction(c),
        }
    }
}

impl Color {
    /// Parses a `<color>` that is not a `color-mix()`.
    pub fn parse(input: &mut Parser) -> Result<Color, ParseError<()>> {
        if let Ok(color) = input.try_parse(DeviceCmyk::parse) {
            return Ok(Color::DeviceCmyk(color));
        }
        cssparser_color::Color::parse(input).map(Color::from)
    }
}

impl DeviceCmyk {
    fn parse(input: &mut Parser) -> Result<DeviceCmyk, ParseError<()>> {
        let is_cmyk = input.expect_function()?.eq_ignore_ascii_case("device-cmyk");
        if !is_cmyk {
            return Err(ParseError::unexpected_token());
        }
        input.parse_nested_block(|input| {
            // the legacy syntax has numbers and commas only, and no alpha
            input.try_parse(Self::parse_legacy).or_else(|_| Self::parse_modern(input))
        })
    }

    fn parse_legacy(input: &mut Parser) -> Result<DeviceCmyk, ParseError<()>> {
        let mut components = [None; 4];
        for (index, component) in components.iter_mut().enumerate() {
            if index > 0 {
                input.expect_comma()?;
            }
            *component = Some(input.expect_number()?.clamp(0.0, 1.0));
        }
        input.expect_exhausted()?;
        Ok(DeviceCmyk { components, alpha: Some(1.0) })
    }

    fn parse_modern(input: &mut Parser) -> Result<DeviceCmyk, ParseError<()>> {
        let mut components = [None; 4];
        for component in &mut components {
            *component = parse_component(input)?;
        }
        let alpha = if input.is_exhausted() {
            Some(1.0)
        } else {
            input.expect_delim('/')?;
            parse_component(input)?
        };
        input.expect_exhausted()?;
        Ok(DeviceCmyk { components, alpha })
    }
}

/// A number or a percentage, clamped to 0 to 1 (a value out of that range is valid), or `none`.
fn parse_component(input: &mut Parser) -> Result<Option<f32>, ParseError<()>> {
    match *input.next()? {
        Token::Number { value, .. } => Ok(Some(value.clamp(0.0, 1.0))),
        Token::Percentage { unit_value, .. } => Ok(Some(unit_value.clamp(0.0, 1.0))),
        Token::Ident(ref name) if name.eq_ignore_ascii_case("none") => Ok(None),
        _ => Err(ParseError::unexpected_token()),
    }
}

impl ToCss for DeviceCmyk {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        dest.write_str("device-cmyk(")?;
        for (index, component) in self.components.iter().enumerate() {
            if index > 0 {
                dest.write_char(' ')?;
            }
            match component {
                Some(value) => value.to_css(dest)?,
                None => dest.write_str("none")?,
            }
        }
        serialize_color_alpha(dest, self.alpha, false)?;
        dest.write_char(')')
    }
}

impl ToCss for Color {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        match self {
            Color::CurrentColor => dest.write_str("currentcolor"),
            Color::Rgba(c) => c.to_css(dest),
            Color::Hsl(c) => c.to_css(dest),
            Color::Hwb(c) => c.to_css(dest),
            Color::Lab(c) => c.to_css(dest),
            Color::Lch(c) => c.to_css(dest),
            Color::Oklab(c) => c.to_css(dest),
            Color::Oklch(c) => c.to_css(dest),
            Color::ColorFunction(c) => c.to_css(dest),
            Color::DeviceCmyk(c) => c.to_css(dest),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(css: &str) -> Option<Color> {
        Parser::new(css).parse_entirely(Color::parse).ok()
    }

    fn cmyk(css: &str) -> ([Option<f32>; 4], Option<f32>) {
        match parse(css) {
            Some(Color::DeviceCmyk(color)) => (color.components, color.alpha),
            other => panic!("{css:?} parsed as {other:?}"),
        }
    }

    #[test]
    fn device_cmyk_has_a_modern_and_a_legacy_syntax() {
        let inks = [Some(0.0), Some(0.81), Some(0.81), Some(0.3)];
        assert_eq!(cmyk("device-cmyk(0 81% 81% 30%)"), (inks, Some(1.0)));
        assert_eq!(cmyk("device-cmyk(0 .81 .81 .3)"), (inks, Some(1.0)));
        assert_eq!(cmyk("DEVICE-CMYK(0, 0.81, 0.81, 0.3)"), (inks, Some(1.0)));
        assert_eq!(cmyk("device-cmyk(0 81% .81 30% / 50%)"), (inks, Some(0.5)));
        assert_eq!(cmyk("device-cmyk(none 0 0 1 / none)"), ([None, Some(0.0), Some(0.0), Some(1.0)], None));
    }

    #[test]
    fn amounts_out_of_range_are_clamped() {
        assert_eq!(cmyk("device-cmyk(-1 200% 2 0 / 7)"), ([Some(0.0), Some(1.0), Some(1.0), Some(0.0)], Some(1.0)));
        assert_eq!(cmyk("device-cmyk(-1, 2, 0, 0)").0, [Some(0.0), Some(1.0), Some(0.0), Some(0.0)]);
    }

    #[test]
    fn invalid_device_cmyk_is_rejected() {
        for css in [
            "device-cmyk()",
            "device-cmyk(0 0 0)",
            "device-cmyk(0 0 0 0 0)",
            "device-cmyk(0 0 0 0 /)",
            "device-cmyk(0 0 0 0, 1)",
            // the legacy syntax has no percentages, no `none` and no alpha
            "device-cmyk(0%, 0%, 0%, 100%)",
            "device-cmyk(0, 0, none, 1)",
            "device-cmyk(0, 0, 0, 1, 0.5)",
            "device-cmyk(0, 0, 0, 1 / 0.5)",
            "device-cmyk(0, 0 0 1)",
            "device-cmyk(0 0 0 10px)",
            "device-cmyk(from red c m y k)",
        ] {
            assert_eq!(parse(css), None, "{css}");
        }
    }

    #[test]
    fn colors_are_serialized() {
        let text = |css: &str| parse(css).unwrap().to_css_string();
        assert_eq!(text("device-cmyk(0, 0.5, 0, 1)"), "device-cmyk(0 0.5 0 1)");
        assert_eq!(text("device-cmyk(none 50% 0 1 / 50%)"), "device-cmyk(none 0.5 0 1 / 0.5)");
        assert_eq!(text("red"), "rgb(255, 0, 0)");
        assert_eq!(text("currentColor"), "currentcolor");
    }
}
