//! The `@font-face` rule (CSS Fonts 4, § 4): the descriptors that Umbruch reads.
//!
//! Supported descriptors: `font-family`, `src` (`local()` and `url()` sources, with `format()`
//! and `tech()`), `font-weight`, `font-stretch` (or `font-width`) and `font-style` with their
//! ranges, and `font-variation-settings`. `unicode-range`, `font-display`,
//! `font-feature-settings`, `font-named-instance` and the metric overrides are accepted and
//! ignored, like the unknown descriptors.

use super::parse::StyleParseError;
use super::properties::specified::{FontFamily, FontStretch, FontStyle, FontVariationSettings, PropertyValue};
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser,
    ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, Token,
};
use log::warn;
use std::path::{Path, PathBuf};

/// A place that the font of a `@font-face` rule can come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontSource {
    /// `local("Name")`: an installed font, by its PostScript or family name.
    Local(String),
    /// `url(...)`: the text of the URL, a file next to the document or a `data:` URI.
    Url(String),
}

/// A `@font-face` rule: a named face of a font family that the document defines.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFaceRule {
    /// The family name that the rule defines (`font-family: "Name"` in the rule).
    pub family: String,
    /// The sources in order of preference.
    pub sources: Vec<FontSource>,
    /// What the face is for.
    pub descriptors: FaceDescriptors,
    /// The directory that relative URLs of the `src` refer to: the one of the style sheet.
    pub base_dir: PathBuf,
}

/// The descriptors of a face that decide which text it is for, and, if its font is variable, what
/// the font properties can set the axes of the font to (CSS Fonts 4, § 4.4).
///
/// The ranges have both of their ends, the smaller one first; a single value is a range with
/// equal ends. `None` is `auto`, the initial value: the face is matched as if the descriptor had
/// the value `normal`, but the axes take what the properties ask for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FaceDescriptors {
    /// `font-weight`
    pub weight: Option<(f32, f32)>,
    /// `font-stretch`, in percent
    pub stretch: Option<(f32, f32)>,
    /// `font-style`
    pub style: Option<FaceStyle>,
    /// `font-variation-settings`
    pub variation_settings: FontVariationSettings,
}

/// The `font-style` of a face.
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum FaceStyle {
    Normal,
    Italic,
    /// The angles in degrees that the face has.
    Oblique(f32, f32),
}

enum Descriptor {
    Family(String),
    Src(Vec<FontSource>),
    Weight(Option<(f32, f32)>),
    Stretch(Option<(f32, f32)>),
    Style(Option<FaceStyle>),
    VariationSettings(FontVariationSettings),
    Ignored,
}

/// Parses the block of a `@font-face` rule. `None` if the rule is invalid: a rule needs a
/// `font-family` and a `src`.
pub fn parse_font_face(input: &mut Parser, base_dir: &Path) -> Option<FontFaceRule> {
    let mut family = None;
    let mut sources = None;
    let mut descriptors = FaceDescriptors::default();
    for item in RuleBodyParser::new(input, &mut DescriptorParser) {
        match item {
            Ok(Descriptor::Family(name)) => family = Some(name),
            Ok(Descriptor::Src(list)) => sources = Some(list),
            Ok(Descriptor::Weight(range)) => descriptors.weight = range,
            Ok(Descriptor::Stretch(range)) => descriptors.stretch = range,
            Ok(Descriptor::Style(style)) => descriptors.style = style,
            Ok(Descriptor::VariationSettings(settings)) => descriptors.variation_settings = settings,
            Ok(Descriptor::Ignored) => {}
            Err((error, text, _location)) => {
                warn!("Could not parse @font-face descriptor {:?}: {:?}", text, error)
            }
        }
    }
    match (family, sources) {
        (Some(family), Some(sources)) => Some(FontFaceRule {
            family,
            sources,
            descriptors,
            base_dir: base_dir.to_path_buf(),
        }),
        _ => {
            warn!("Ignoring a @font-face rule without a valid font-family and src");
            None
        }
    }
}

fn invalid() -> ParseError<StyleParseError> {
    ParseError { kind: cssparser::ParseErrorKind::Custom(StyleParseError::InvalidValue) }
}

struct DescriptorParser;

impl<'i> DeclarationParser<'i> for DescriptorParser {
    type Declaration = Descriptor;
    type Error = StyleParseError;

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Descriptor, ParseError<StyleParseError>> {
        let descriptor = match_ignore_ascii_case! { &name,
            "font-family" => match FontFamily::from_css_property_value(input)? {
                FontFamily::Named(name) => Descriptor::Family(name),
                // a generic family cannot be defined
                _ => return Err(invalid()),
            },
            "src" => Descriptor::Src(parse_src(input)),
            "font-weight" => Descriptor::Weight(parse_range(input, parse_weight)?),
            // (`font-width` is the name in CSS Fonts 4, and `font-stretch` the older one)
            "font-stretch" | "font-width" => Descriptor::Stretch(parse_range(input, |input| {
                FontStretch::from_css_property_value(input).map(FontStretch::percent)
            })?),
            "font-style" => Descriptor::Style(parse_style(input)?),
            "font-variation-settings" => {
                Descriptor::VariationSettings(FontVariationSettings::from_css_property_value(input)?)
            },
            _ => {
                // accepted and ignored
                while input.next().is_ok() {}
                Descriptor::Ignored
            },
        };
        input.expect_exhausted()?;
        Ok(descriptor)
    }
}

impl<'i> AtRuleParser<'i> for DescriptorParser {
    type Prelude = ();
    type AtRule = Descriptor;
    type Error = StyleParseError;
}

impl<'i> QualifiedRuleParser<'i> for DescriptorParser {
    type Prelude = ();
    type QualifiedRule = Descriptor;
    type Error = StyleParseError;
}

impl<'i> RuleBodyItemParser<'i, Descriptor, StyleParseError> for DescriptorParser {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

fn is_auto(input: &mut Parser) -> bool {
    input.try_parse(|input| input.expect_ident_matching("auto")).is_ok()
}

/// `auto | <value>{1,2}`: a range, whose ends can be in any order.
fn parse_range<'i>(
    input: &mut Parser<'i>,
    mut value: impl FnMut(&mut Parser<'i>) -> Result<f32, ParseError<StyleParseError>>,
) -> Result<Option<(f32, f32)>, ParseError<StyleParseError>> {
    if is_auto(input) {
        return Ok(None);
    }
    let first = value(input)?;
    let second = input.try_parse(value).unwrap_or(first);
    Ok(Some((first.min(second), first.max(second))))
}

/// `normal | bold | <number [1,1000]>`
fn parse_weight<'i>(input: &mut Parser<'i>) -> Result<f32, ParseError<StyleParseError>> {
    match *input.next()? {
        Token::Ident(ref ident) => match_ignore_ascii_case! { ident,
            "normal" => Ok(400.0),
            "bold" => Ok(700.0),
            _ => Err(invalid()),
        },
        Token::Number { value, .. } if (1.0..=1000.0).contains(&value) => Ok(value),
        _ => Err(invalid()),
    }
}

/// `auto | normal | italic | oblique <angle [-90deg,90deg]>{0,2}`
fn parse_style<'i>(input: &mut Parser<'i>) -> Result<Option<FaceStyle>, ParseError<StyleParseError>> {
    if is_auto(input) {
        return Ok(None);
    }
    let ident = input.expect_ident()?.clone();
    let style = match_ignore_ascii_case! { &ident,
        "normal" => FaceStyle::Normal,
        "italic" => FaceStyle::Italic,
        "oblique" => {
            // (what follows and is no angle makes the descriptor invalid)
            let (lo, hi) = input
                .try_parse(|input| parse_range(input, FontStyle::parse_angle))
                .ok()
                .flatten()
                .unwrap_or((FontStyle::DEFAULT_ANGLE, FontStyle::DEFAULT_ANGLE));
            FaceStyle::Oblique(lo, hi)
        },
        _ => return Err(invalid()),
    };
    Ok(Some(style))
}

/// The comma-separated list of sources. A source that is not valid or that is of a format that
/// Umbruch cannot read is left out (CSS Fonts 4 § 4.3: the others are still used).
fn parse_src(input: &mut Parser) -> Vec<FontSource> {
    let mut sources = vec![];
    loop {
        match input.parse_until_before(cssparser::Delimiter::Comma, parse_source) {
            Ok(Some(source)) => sources.push(source),
            Ok(None) => {}
            Err(error) => warn!("Skipping an invalid font source: {:?}", error),
        }
        if input.next().is_err() {
            break;
        }
    }
    sources
}

/// One source: `url(...) [format(...)]? [tech(...)]?` or `local(...)`. `None` for a source that
/// is valid but not usable.
fn parse_source<'i>(
    input: &mut Parser<'i>,
) -> Result<Option<FontSource>, ParseError<StyleParseError>> {
    let token = input.next()?.clone();
    let source = match token {
        Token::UnquotedUrl(url) => FontSource::Url(url.to_string()),
        Token::Function(function) if function.eq_ignore_ascii_case("url") => {
            FontSource::Url(input.parse_nested_block(|input| Ok(input.expect_string()?.to_string()))?)
        }
        Token::Function(function) if function.eq_ignore_ascii_case("local") => {
            let name = input.parse_nested_block(|input| {
                if let Ok(string) = input.try_parse(|input| input.expect_string().cloned()) {
                    return Ok(string.to_string());
                }
                // unquoted: identifiers joined by spaces
                let mut name = input.expect_ident()?.to_string();
                while let Ok(next) = input.try_parse(|input| input.expect_ident().cloned()) {
                    name.push(' ');
                    name.push_str(&next);
                }
                Ok(name)
            })?;
            FontSource::Local(name)
        }
        _ => return Err(invalid()),
    };

    let mut usable = true;
    while !input.is_exhausted() {
        let token = input.next()?.clone();
        match token {
            Token::Function(function) if function.eq_ignore_ascii_case("format") => {
                let format = input.parse_nested_block(|input| {
                    Ok(match input.next()? {
                        Token::QuotedString(s) | Token::Ident(s) => s.to_string(),
                        _ => return Err(invalid()),
                    })
                })?;
                usable &= is_supported_format(&format);
            }
            Token::Function(function) if function.eq_ignore_ascii_case("tech") => {
                input.parse_nested_block(|input| {
                    while input.next().is_ok() {}
                    Ok::<_, ParseError<StyleParseError>>(())
                })?;
            }
            _ => return Err(invalid()),
        }
    }
    // (a `local()` source has neither)
    if matches!(source, FontSource::Local(_)) && !usable {
        return Ok(None);
    }
    Ok(usable.then_some(source))
}

/// The font formats that can be embedded: TrueType and OpenType files and collections, and
/// WOFF and WOFF2 files, which are decoded to those (see `layout::text::woff`).
fn is_supported_format(format: &str) -> bool {
    matches!(
        format.to_ascii_lowercase().as_str(),
        "truetype"
            | "opentype"
            | "collection"
            | "truetype-variations"
            | "opentype-variations"
            | "woff"
            | "woff2"
            | "woff-variations"
            | "woff2-variations"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(css: &str) -> Option<FontFaceRule> {
        let mut parser = Parser::new(css);
        parse_font_face(&mut parser, Path::new("/doc"))
    }

    #[test]
    fn reads_the_descriptors() {
        let rule = parse(
            "font-family: 'My Font'; font-weight: 300 600; font-style: italic;
             src: local(Foo Bar), url(a.woff2) format('woff2'), url('a.ttf') format(truetype), url(b.otf);",
        )
        .unwrap();
        assert_eq!(rule.family, "My Font");
        assert_eq!(rule.descriptors.weight, Some((300.0, 600.0)));
        assert_eq!(rule.descriptors.style, Some(FaceStyle::Italic));
        assert_eq!(
            rule.sources,
            [
                FontSource::Local("Foo Bar".into()),
                FontSource::Url("a.woff2".into()),
                FontSource::Url("a.ttf".into()),
                FontSource::Url("b.otf".into()),
            ]
        );
        assert_eq!(rule.base_dir, Path::new("/doc"));
    }

    #[test]
    fn defaults_and_keywords() {
        let rule = parse("font-family: A B; src: url(x.ttf); font-weight: bold").unwrap();
        assert_eq!(rule.family, "A B");
        assert_eq!(rule.descriptors, FaceDescriptors { weight: Some((700.0, 700.0)), ..Default::default() });
        let rule = parse("font-family: A; src: url(x.ttf); font-style: oblique 10deg 20deg").unwrap();
        assert_eq!(rule.descriptors.style, Some(FaceStyle::Oblique(10.0, 20.0)));
        assert_eq!(rule.descriptors.weight, None);
    }

    fn descriptors(css: &str) -> FaceDescriptors {
        parse(&format!("font-family: A; src: url(x.ttf); {css}")).unwrap().descriptors
    }

    #[test]
    fn ranges_of_the_descriptors() {
        assert_eq!(descriptors("font-weight: normal bold").weight, Some((400.0, 700.0)));
        assert_eq!(descriptors("font-stretch: 80% expanded").stretch, Some((80.0, 125.0)));
        assert_eq!(descriptors("font-width: condensed").stretch, Some((75.0, 75.0)));
        assert_eq!(descriptors("font-style: oblique").style, Some(FaceStyle::Oblique(14.0, 14.0)));
        assert_eq!(descriptors("font-style: oblique -5deg").style, Some(FaceStyle::Oblique(-5.0, -5.0)));
        // the ends are swapped if the first one is the larger one
        assert_eq!(descriptors("font-weight: 900 100").weight, Some((100.0, 900.0)));
        assert_eq!(descriptors("font-stretch: 150% 50%").stretch, Some((50.0, 150.0)));
        assert_eq!(descriptors("font-style: oblique 20deg -20deg").style, Some(FaceStyle::Oblique(-20.0, 20.0)));
        // `auto` is what they are without a declaration
        let auto = "font-weight: 700; font-weight: auto; font-stretch: 50%; font-stretch: auto; font-style: italic; font-style: auto";
        assert_eq!(descriptors(auto), FaceDescriptors::default());
        // invalid declarations are left out
        let invalid = "font-weight: 100 200 300; font-weight: auto 400; font-stretch: 100 200; font-stretch: -10%;
            font-style: italic 10deg; font-style: oblique 100deg; font-style: oblique 1deg 2deg 3deg";
        assert_eq!(descriptors(invalid), FaceDescriptors::default());
    }

    #[test]
    fn variation_settings_of_a_face() {
        let settings = descriptors("font-variation-settings: 'wght' 300, 'GRAD' 5").variation_settings;
        assert_eq!(settings.iter().collect::<Vec<_>>(), [(*b"GRAD", 5.0), (*b"wght", 300.0)]);
    }

    #[test]
    fn invalid_rules_are_dropped() {
        assert!(parse("src: url(x.ttf)").is_none());
        assert!(parse("font-family: A").is_none());
        // a generic family cannot be defined
        assert!(parse("font-family: serif; src: url(x.ttf)").is_none());
    }

    #[test]
    fn invalid_descriptors_do_not_spoil_the_others() {
        let rule = parse("font-family: A; src: url(x.ttf); font-weight: 5000; unicode-range: U+0-7F; font-display: swap")
            .unwrap();
        assert_eq!(rule.descriptors, FaceDescriptors::default());
    }

    #[test]
    fn unusable_sources_are_skipped() {
        let rule = parse("font-family: A; src: url(x.eot) format('embedded-opentype'), 12px, url(y.ttf)").unwrap();
        assert_eq!(rule.sources, [FontSource::Url("y.ttf".into())]);
    }
}
