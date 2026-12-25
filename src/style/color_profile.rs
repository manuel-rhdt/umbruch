//! The `@color-profile device-cmyk` rule (CSS Color 5, § 9): the ICC profile of the press and the paper that
//! the document is printed with, which says what the amounts of ink of `device-cmyk()` are.
//!
//! The profile becomes the output intent of the PDF; the colours are not converted with it. Of the
//! descriptors, `src` is read and `rendering-intent` and `components` are accepted and ignored, like
//! the unknown ones. The profiles with a name of the author (`@color-profile --name`), for `color(--name …)`,
//! are not supported.
//!
//! <https://drafts.csswg.org/css-color-5/#at-profile>

use super::parse::StyleParseError;
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState, QualifiedRuleParser, RuleBodyItemParser,
    RuleBodyParser, match_ignore_ascii_case,
};
use log::warn;
use std::path::{Path, PathBuf};

/// A `@color-profile device-cmyk` rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmykProfileRule {
    /// The text of the URL: a file next to the style sheet or a `data:` URI.
    pub src: String,
    /// The directory that a relative URL refers to: the one of the style sheet.
    pub base_dir: PathBuf,
}

/// An ICC profile of a CMYK output (four inks, of the class `prtr`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmykProfile {
    pub data: Vec<u8>,
    /// The name that the profile has for people, if it has one.
    pub description: Option<String>,
    /// Whether it is a profile of version 4 (or 3), which PDF/A-1 does not allow.
    pub version4: bool,
}

/// Parses what is between `@color-profile` and the block: `false` for a name that is not `device-cmyk`.
pub fn parse_rule_name(input: &mut Parser) -> Result<bool, ParseError<StyleParseError>> {
    let name = input.expect_ident()?.clone();
    input.expect_exhausted()?;
    if name.eq_ignore_ascii_case("device-cmyk") {
        return Ok(true);
    }
    if name.starts_with("--") {
        warn!("Ignoring `@color-profile {name}`: only the profile of `device-cmyk` is supported");
        return Ok(false);
    }
    Err(ParseError { kind: cssparser::ParseErrorKind::Custom(StyleParseError::InvalidValue) })
}

/// Parses the block of the rule. `None` if it has no valid `src`, which it needs.
pub fn parse_rule_body(input: &mut Parser, base_dir: &Path) -> Option<CmykProfileRule> {
    let mut src = None;
    for item in RuleBodyParser::new(input, &mut DescriptorParser) {
        match item {
            Ok(Some(url)) => src = Some(url),
            Ok(None) => {}
            Err((error, text, _location)) => warn!("Could not parse @color-profile descriptor {:?}: {:?}", text, error),
        }
    }
    if src.is_none() {
        warn!("Ignoring a @color-profile rule without a valid src");
    }
    src.map(|src| CmykProfileRule { src, base_dir: base_dir.to_path_buf() })
}

impl CmykProfileRule {
    /// Reads the profile. `None` if there is none or if it is not one of a CMYK output, which is logged.
    pub fn load(&self) -> Option<CmykProfile> {
        let data = match crate::resource::read(&self.src, &self.base_dir, &self.base_dir) {
            Ok(data) => data,
            Err(error) => {
                log::error!("@color-profile device-cmyk: cannot read the profile `{}`: {}", self.name(), error);
                return None;
            }
        };
        let info = match lemon_pdf::icc::inspect_profile(&data) {
            Ok(info) => info,
            Err(why) => {
                log::error!("@color-profile device-cmyk: `{}` is not a usable ICC profile: {}", self.name(), why);
                return None;
            }
        };
        if info.components != 4 || info.class != *b"prtr" {
            log::error!(
                "@color-profile device-cmyk: `{}` is not the profile of a CMYK output (it has {} components and the class `{}`)",
                self.name(),
                info.components,
                String::from_utf8_lossy(&info.class),
            );
            return None;
        }
        let description = lemon_pdf::icc::profile_description(&data);
        Some(CmykProfile { data, description, version4: info.major_version >= 3 })
    }

    /// The URL for a message: a `data:` URI can be long.
    fn name(&self) -> &str {
        if self.src.starts_with("data:") { "data:…" } else { &self.src }
    }
}

struct DescriptorParser;

impl<'i> DeclarationParser<'i> for DescriptorParser {
    /// The URL of `src`, or `None` for a descriptor that is ignored.
    type Declaration = Option<String>;
    type Error = StyleParseError;

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Option<String>, ParseError<StyleParseError>> {
        let src = match_ignore_ascii_case! { &name,
            "src" => Some(input.expect_url()?.to_string()),
            _ => {
                while input.next().is_ok() {}
                None
            },
        };
        input.expect_exhausted()?;
        Ok(src)
    }
}

impl<'i> AtRuleParser<'i> for DescriptorParser {
    type Prelude = ();
    type AtRule = Option<String>;
    type Error = StyleParseError;
}

impl<'i> QualifiedRuleParser<'i> for DescriptorParser {
    type Prelude = ();
    type QualifiedRule = Option<String>;
    type Error = StyleParseError;
}

impl<'i> RuleBodyItemParser<'i, Option<String>, StyleParseError> for DescriptorParser {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::style::parse::Styles;

    fn src(css: &str) -> Option<String> {
        let mut styles = Styles::empty();
        styles.parse_css(css);
        styles.cmyk_profile().map(|rule| rule.src.clone())
    }

    #[test]
    fn the_last_rule_with_a_source_wins() {
        assert_eq!(src("@color-profile device-cmyk { src: url(a.icc) }").as_deref(), Some("a.icc"));
        assert_eq!(
            src("@color-profile DEVICE-CMYK { rendering-intent: perceptual; src: url('b.icc'); components: c, m, y, k }").as_deref(),
            Some("b.icc")
        );
        let two = "@color-profile device-cmyk { src: url(a.icc) } @color-profile device-cmyk { src: url(b.icc) }";
        assert_eq!(src(two).as_deref(), Some("b.icc"));
        let nested = "@media print { @color-profile device-cmyk { src: url(a.icc) } } @media screen { @color-profile device-cmyk { src: url(b.icc) } }";
        assert_eq!(src(nested).as_deref(), Some("a.icc"));
    }

    #[test]
    fn rules_that_are_not_usable_are_ignored() {
        for css in [
            "@color-profile device-cmyk { }",
            "@color-profile device-cmyk { src: a.icc }",
            "@color-profile { src: url(a.icc) }",
            "@color-profile --press { src: url(a.icc) }",
            "@color-profile press { src: url(a.icc) }",
            "@color-profile device-cmyk press { src: url(a.icc) }",
        ] {
            assert_eq!(src(css), None, "{css}");
        }
    }

    #[test]
    fn the_rules_of_the_author_can_be_read_again() {
        let mut styles = Styles::empty();
        styles.parse_css("@color-profile device-cmyk { src: url(a.icc) }");
        styles.clear_author_rules();
        assert!(styles.cmyk_profile().is_none());
    }
}
