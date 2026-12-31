//! Container style queries: `@container style(--name: value)`.
//! https://drafts.csswg.org/css-conditional-5/#container-queries
//!
//! A rule in `@container` applies to an element if the condition is true for a *container*: the
//! closest ancestor, or the closest one with a given `container-name`. A style query asks for the
//! computed custom properties of the container. They are known when the rules of the element are
//! matched, because the style of an element is computed after the one of its parent.
//!
//! The other queries are not supported: the ones for the size of a container (which is only
//! known after the layout), for the scroll state, for properties that are not custom properties,
//! and ranges (`style(--n > 3)`). As CSS prescribes for features that are not known, a condition
//! that has one selects no container, so it does not match, also with `not` or `or`.

use std::sync::Arc;

use cssparser::{ParseError, Parser, ToCss, Token};

use super::properties::custom::{self, CustomProperties};
use super::properties::specified::ContainerName;
use crate::parser::ParsedData;
use crate::style::properties::computed::ComputedValues;
use crate::tree::{DomRef, TreeLinked};

type Result<T> = std::result::Result<T, ParseError<()>>;

/// The conditions of an `@container` rule, separated by commas. Each one selects its own
/// container, and the rule applies if one of them matches.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerConditions(Vec<Condition>);

/// `<container-name>? <container-query>?`, at least one of the two.
#[derive(Debug, Clone, PartialEq)]
struct Condition {
    name: Option<Box<str>>,
    /// Without a query, a container of the name has to exist.
    query: Option<Query>,
}

#[derive(Debug, Clone, PartialEq)]
enum Query {
    Not(Box<Query>),
    All(Vec<Query>),
    Any(Vec<Query>),
    /// `style(--name)`: whether the property has a value.
    IsSet(String),
    /// `style(--name: value)`, with the text of the value.
    HasValue(String, String),
    /// What the syntax allows for the queries of other versions of CSS.
    Unsupported,
}

impl ContainerConditions {
    /// Parses the prelude of `@container`. Gives the conditions, without the ones that are not
    /// supported, which never match, and the text of those.
    pub fn parse(input: &mut Parser) -> Result<(Self, Vec<String>)> {
        let mut unsupported = vec![];
        let conditions = input.parse_comma_separated(|input| {
            input.skip_whitespace();
            let start = input.position();
            let condition = condition(input)?;
            let is_unsupported = condition.query.as_ref().is_some_and(Query::is_unsupported);
            if is_unsupported {
                unsupported.push(input.slice_from(start).trim().to_owned());
            }
            Ok((!is_unsupported).then_some(condition))
        })?;
        Ok((ContainerConditions(conditions.into_iter().flatten().collect()), unsupported))
    }

    /// Whether no condition can match.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the conditions are true for an element. `closest` is the closest node that can be
    /// its container: its parent, or the originating element of a pseudo-element.
    pub fn match_from(&self, closest: Option<&DomRef>) -> bool {
        self.0.iter().any(|condition| condition.matches(closest))
    }
}

impl Condition {
    fn matches(&self, closest: Option<&DomRef>) -> bool {
        let has_name = |style: &ComputedValues| match &self.name {
            Some(name) => style.box_.container_name.contains(name),
            None => true,
        };
        let mut containers = containers(closest);
        let Some(style) = containers.find(has_name) else {
            return false;
        };
        let Some(query) = &self.query else {
            return true;
        };
        // (what `inherit` stands for in a query)
        let parent = containers.next().map(|style| style.custom).unwrap_or_default();
        query.matches(&style.custom, &parent)
    }
}

/// The styles of the elements from `closest` on, the closest first. The elements in an `<svg>` have
/// no computed style: what they inherit is the style of the `<svg>`, the next one here.
fn containers(closest: Option<&DomRef>) -> impl Iterator<Item = ComputedValues> {
    std::iter::successors(closest.cloned(), |node| node.parent())
        .filter(|node| matches!(node.html_data, ParsedData::Element(_)))
        .filter_map(|node| node.style())
}

impl Query {
    fn is_unsupported(&self) -> bool {
        match self {
            Query::Not(query) => query.is_unsupported(),
            Query::All(queries) | Query::Any(queries) => queries.iter().any(Query::is_unsupported),
            Query::IsSet(_) | Query::HasValue(..) => false,
            Query::Unsupported => true,
        }
    }

    /// Whether the query is true for a container with the custom properties `container`, whose
    /// parent has the ones in `parent`.
    fn matches(&self, container: &CustomProperties, parent: &CustomProperties) -> bool {
        match self {
            Query::Not(query) => !query.matches(container, parent),
            Query::All(queries) => queries.iter().all(|query| query.matches(container, parent)),
            Query::Any(queries) => queries.iter().any(|query| query.matches(container, parent)),
            Query::IsSet(name) => container.get(name).is_some(),
            Query::HasValue(name, value) => {
                // The value is the one that the property would have if it were declared for the
                // container: a `var()` without a value makes it a property that is not set.
                let expected = match value.to_ascii_lowercase().as_str() {
                    "initial" => None,
                    "inherit" | "unset" => parent.get(name).map(str::to_owned),
                    "revert" | "revert-layer" => return false,
                    _ => custom::substitute(value, &mut |name| container.get(name).map(str::to_owned)),
                };
                match (container.get(name), expected) {
                    (Some(value), Some(expected)) => value == expected || canonical(value) == canonical(&expected),
                    (None, None) => true,
                    _ => false,
                }
            }
            Query::Unsupported => false,
        }
    }
}

/// The tokens of a value, as a text to compare: comments, and how much white space there is
/// between two tokens, make no difference.
fn canonical(text: &str) -> String {
    /// (no token contains it)
    const END: char = '\0';
    fn write(input: &mut Parser, out: &mut String) {
        let mut space = false;
        let mut first = true;
        while let Ok(token) = input.next_including_whitespace_and_comments().cloned() {
            match token {
                Token::WhiteSpace(_) => {
                    space = true;
                    continue;
                }
                Token::Comment(_) => continue,
                _ => {}
            }
            if std::mem::take(&mut space) && !first {
                out.push_str(" \0");
            }
            first = false;
            // (writing to a string does not fail)
            let _ = token.to_css(out);
            out.push(END);
            let close = match token {
                Token::Function(_) | Token::ParenthesisBlock => ')',
                Token::SquareBracketBlock => ']',
                Token::CurlyBracketBlock => '}',
                _ => continue,
            };
            let _ = input.parse_nested_block(|input| {
                write(input, out);
                Ok::<_, ParseError<()>>(())
            });
            out.push(close);
            out.push(END);
        }
    }
    let mut out = String::with_capacity(2 * text.len());
    write(&mut Parser::new(text), &mut out);
    out
}

fn condition<'i>(input: &mut Parser<'i>) -> Result<Condition> {
    let name = input.try_parse(ContainerName::parse_one).ok();
    let query = if input.is_exhausted() { None } else { Some(combination(input, container_operand)?) };
    if name.is_none() && query.is_none() {
        return Err(ParseError::custom(()));
    }
    Ok(Condition { name, query })
}

/// `not X`, `X`, `X and Y and ...` or `X or Y or ...`, where `operand` parses the X and Y.
fn combination<'i>(input: &mut Parser<'i>, operand: fn(&mut Parser<'i>) -> Result<Query>) -> Result<Query> {
    if input.try_parse(|input| input.expect_ident_matching("not")).is_ok() {
        return Ok(Query::Not(Box::new(operand(input)?)));
    }
    let first = operand(input)?;
    // (`and` and `or` do not mix without parentheses: what is left makes the query invalid)
    for (joiner, combine) in [("and", Query::All as fn(Vec<Query>) -> Query), ("or", Query::Any)] {
        if input.try_parse(|input| input.expect_ident_matching(joiner)).is_err() {
            continue;
        }
        let mut operands = vec![first, operand(input)?];
        while input.try_parse(|input| input.expect_ident_matching(joiner)).is_ok() {
            operands.push(operand(input)?);
        }
        return Ok(combine(operands));
    }
    Ok(first)
}

/// `<query-in-parens>`: `(...)`, `style(...)` or something that is not supported.
fn container_operand<'i>(input: &mut Parser<'i>) -> Result<Query> {
    match input.next()?.clone() {
        Token::ParenthesisBlock => {
            input.parse_nested_block(|input| Ok(or_unsupported(input, |input| combination(input, container_operand))))
        }
        Token::Function(name) if name.eq_ignore_ascii_case("style") => {
            input.parse_nested_block(|input| Ok(or_unsupported(input, style_query)))
        }
        Token::Function(_) => input.parse_nested_block(|input| Ok(unsupported(input))),
        _ => Err(ParseError::custom(())),
    }
}

/// `<style-query>`: a feature, or a combination of features in parentheses.
fn style_query<'i>(input: &mut Parser<'i>) -> Result<Query> {
    match input.try_parse(style_feature) {
        Ok(feature) => Ok(feature),
        Err(_) => combination(input, style_operand),
    }
}

/// `<style-in-parens>`
fn style_operand<'i>(input: &mut Parser<'i>) -> Result<Query> {
    match input.next()?.clone() {
        Token::ParenthesisBlock => input.parse_nested_block(|input| Ok(or_unsupported(input, style_query))),
        Token::Function(_) => input.parse_nested_block(|input| Ok(unsupported(input))),
        _ => Err(ParseError::custom(())),
    }
}

/// `--name` or `--name: value`
fn style_feature<'i>(input: &mut Parser<'i>) -> Result<Query> {
    let name = input.expect_ident()?.to_string();
    if !custom::is_custom_property(&name) {
        return Err(ParseError::custom(()));
    }
    if input.is_exhausted() {
        return Ok(Query::IsSet(name));
    }
    input.expect_colon()?;
    let start = input.position();
    while let Ok(token) = input.next() {
        // not a value of a declaration, or a range
        if matches!(token, Token::Semicolon | Token::Delim('!' | '<' | '>' | '=')) || token.is_parse_error() {
            return Err(ParseError::custom(()));
        }
    }
    Ok(Query::HasValue(name, input.slice_from(start).trim().to_owned()))
}

/// What `parse` makes of all of the input, else a query that is not supported.
fn or_unsupported<'i>(input: &mut Parser<'i>, parse: impl FnOnce(&mut Parser<'i>) -> Result<Query>) -> Query {
    let state = input.state();
    if let Ok(query) = parse(input) {
        if input.is_exhausted() {
            return query;
        }
    }
    input.reset(&state);
    unsupported(input)
}

fn unsupported(input: &mut Parser) -> Query {
    while input.next().is_ok() {}
    Query::Unsupported
}

impl ContainerName {
    /// One name: an identifier that is not a keyword of `container-name` or of `@container`.
    pub(super) fn parse_one<'i>(input: &mut Parser<'i>) -> Result<Box<str>> {
        let ident = input.expect_ident()?;
        let reserved = [
            "none", "and", "not", "or", "inherit", "initial", "unset", "revert", "revert-layer", "default",
        ];
        if reserved.iter().any(|keyword| ident.eq_ignore_ascii_case(keyword)) {
            return Err(ParseError::custom(()));
        }
        Ok((&**ident).into())
    }

    fn contains(&self, name: &str) -> bool {
        self.0.as_deref().is_some_and(|names: &[Box<str>]| names.iter().any(|other| **other == *name))
    }
}

/// `none | <custom-ident>+`
pub fn parse_container_name<'i>(input: &mut Parser<'i>) -> Result<ContainerName> {
    if input.try_parse(|input| input.expect_ident_matching("none")).is_ok() {
        return Ok(ContainerName(None));
    }
    let mut names = vec![ContainerName::parse_one(input)?];
    while let Ok(name) = input.try_parse(ContainerName::parse_one) {
        names.push(name);
    }
    Ok(ContainerName(Some(Arc::from(names))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<(ContainerConditions, Vec<String>)> {
        Parser::new(text).parse_entirely(|input| ContainerConditions::parse(input)).ok()
    }

    /// Whether `query` is true for a container that has the custom properties `container` and a
    /// parent with `--p: parent`.
    fn matches(query: &str, container: &[(&str, &str)]) -> bool {
        let (conditions, unsupported) = parse(query).unwrap();
        assert!(unsupported.is_empty(), "{query}: {unsupported:?}");
        let parent = custom::compute(&CustomProperties::default(), [("--p", "parent")].into_iter());
        let container = custom::compute(&parent, container.iter().copied());
        conditions.0.iter().any(|condition| condition.query.as_ref().unwrap().matches(&container, &parent))
    }

    #[test]
    fn values() {
        let container = [("--a", "x"), ("--empty", ""), ("--same", "x"), ("--list", "1px  /* c */ solid rgb(1, 2)")];
        for query in [
            "style(--a: x)", "STYLE( --a:x )", "style(--a)", "style(--empty)", "style(--empty:)",
            "style(--a: var(--same))", "style(--a: var(--none, x))", "style(--list: 1px solid /**/ rgb(1,  2))",
            "style(--none: initial)", "style(--none: var(--none))", "style(--p: inherit)", "style(--p: unset)",
        ] {
            assert!(matches(query, &container), "{query}");
        }
        for query in [
            // (the names and values are case-sensitive)
            "style(--a: X)", "style(--A: x)", "style(--a: y)", "style(--a: x x)", "style(--none)", "style(--none: x)",
            "style(--none:)", "style(--a: initial)", "style(--a: inherit)", "style(--a: revert)", "style(--a: \"x\")",
            // (the value of a custom property is its text, not what it computes to)
            "style(--list: 1px solid rgb(1, 3))", "style(--a: var(--none))",
        ] {
            assert!(!matches(query, &container), "{query}");
        }
    }

    #[test]
    fn tokens_that_only_look_the_same_differ() {
        assert_eq!(canonical("a/**/b"), canonical("a/* */b"));
        assert_ne!(canonical("a/**/b"), canonical("ab"));
        assert_ne!(canonical("a b"), canonical("a/**/b"));
        assert_ne!(canonical("(a) b"), canonical("(a b)"));
        assert_eq!(canonical("f( a )"), canonical("f(a)"));
    }

    #[test]
    fn logic() {
        let container = [("--a", "1"), ("--b", "2")];
        for query in [
            "not style(--a: 2)", "style(--a: 1) and style(--b: 2)", "style(--a: 2) or style(--b: 2)",
            "(style(--a: 1))", "not (style(--a: 1) and style(--b: 1))", "style((--a: 1) and (--b: 2))",
            "style(not (--a: 2))", "style((--a: 2) or ((--b: 2) and (not (--c))))", "style((--a))",
            "style(--a: 2), style(--b: 2)", "NOT style(--a: 2)", "style(--a) and style(--b) and style(--a: 1)",
        ] {
            assert!(matches(query, &container), "{query}");
        }
        for query in [
            "not style(--a: 1)", "style(--a: 1) and style(--b: 1)", "style(--a: 2) or style(--b: 1)",
            "style(--a: 2), style(--b: 1)", "style((--a) and (--c))",
        ] {
            assert!(!matches(query, &container), "{query}");
        }
    }

    #[test]
    fn conditions_that_are_not_supported_are_left_out() {
        for query in [
            "(width > 10px)", "(min-width: 10px)", "card (width > 10px)", "not (width > 10px)",
            "style(--a: 1) or (width > 10px)", "style(color: red)", "style(--a > 1)", "style(1 < --a < 3)",
            "scroll-state(stuck: top)", "style((--a: 1) or (color: red))", "style(--a: 1 !important)", "style()",
            "style(--a: 1; --b: 2)", "style((--a) and (--b) or (--c))", "style(--)",
        ] {
            let (conditions, unsupported) = parse(query).unwrap_or_else(|| panic!("{query}"));
            assert!(conditions.is_empty(), "{query}");
            assert_eq!(unsupported, [query]);
        }
        let (conditions, unsupported) = parse("(width > 10px), style(--a)").unwrap();
        assert_eq!((conditions.0.len(), unsupported), (1, vec!["(width > 10px)".to_owned()]));
    }

    #[test]
    fn names() {
        let name = |text: &str| parse(text).unwrap().0.0[0].name.as_deref().map(str::to_owned);
        assert_eq!(name("card").as_deref(), Some("card"));
        assert_eq!(name("card style(--a)").as_deref(), Some("card"));
        assert_eq!(name("card not style(--a)").as_deref(), Some("card"));
        assert_eq!(name("not style(--a)"), None);
    }

    #[test]
    fn preludes_that_are_not_valid() {
        for text in [
            "", ",", "style(--a),", "none", "none style(--a)", "or", "card other", "style(--a) style(--b)", "--a: 1",
            "style(--a) and style(--b) or style(--c)", "not not style(--a)", "style(--a) and", "\"card\"",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }
}
