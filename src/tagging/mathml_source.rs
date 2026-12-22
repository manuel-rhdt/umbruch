//! The MathML source of a formula as an XML document of its own, for the file that is associated
//! with the `Formula` structure element in PDF 2.0 (ISO 32000-2, 14.13).
//!
//! It is written from the DOM, so it has the structure that the author wrote, including invisible
//! operators and annotations. It has to stand on its own and be MathML that an application can
//! hand to a MathML processor, so some things are not copied:
//!
//! - Elements with `display: none` (which layout leaves out as well), except the annotations of
//!   `semantics`, which are never displayed.
//! - Text directly in an element that is not a token: it is not displayed either.
//! - Foreign content (HTML or SVG in a token) becomes its text, an image its `alt`. An
//!   `annotation-xml` that is not MathML and an annotation that refers to a file are left out.
//! - Attributes that only mean something in the HTML document (`class`, `style`, `data-*`, event
//!   handlers), that load something (`src`) or that run something (`javascript:` links).

use html5ever::{QualName, ns};

use crate::parser::{ElementData, ParsedData};
use crate::tree::{DomRef, TreeLinked};

use super::{attribute, collapse_whitespace};

/// The XML of a `<math>` element. `None` if `node` is not one.
pub fn serialize(node: &DomRef) -> Option<String> {
    match &node.html_data {
        ParsedData::Element(element) if element.name.ns == ns!(mathml) && &*element.name.local == "math" => {
            let mut out = String::new();
            write_element(node, element, true, &mut out);
            Some(out)
        }
        _ => None,
    }
}

fn is_token(name: &str) -> bool {
    matches!(name, "mi" | "mn" | "mo" | "mtext" | "ms" | "annotation" | "ci" | "cn" | "csymbol" | "cs")
}

fn write_element(node: &DomRef, element: &ElementData, root: bool, out: &mut String) {
    let name = &*element.name.local;
    out.push('<');
    out.push_str(name);
    if root {
        out.push_str(" xmlns=\"http://www.w3.org/1998/Math/MathML\"");
    }
    for (attribute_name, attribute) in element.attributes.borrow().iter() {
        if let Some(attribute_name) = kept_attribute(attribute_name, &attribute.value) {
            out.push(' ');
            out.push_str(&attribute_name);
            out.push_str("=\"");
            escape(&attribute.value, true, out);
            out.push('"');
        }
    }
    let start = out.len();
    out.push('>');
    write_children(node, name, out);
    if out.len() == start + 1 {
        out.truncate(start);
        out.push_str("/>");
    } else {
        out.push_str("</");
        out.push_str(name);
        out.push('>');
    }
}

fn write_children(node: &DomRef, parent: &str, out: &mut String) {
    let token = is_token(parent);
    for child in TreeLinked::children(node) {
        match &child.html_data {
            ParsedData::Text(text) if token => escape(&text.borrow(), false, out),
            ParsedData::Element(element) => {
                if !is_kept(&child, element) {
                    continue;
                }
                if element.name.ns == ns!(mathml) && is_xml_name(&element.name.local) {
                    write_element(&child, element, false, out);
                    continue;
                }
                let mut text = String::new();
                foreign_text(&child, &mut text);
                if token {
                    escape(&text, false, out);
                } else {
                    // the element is an operand (of a fraction, say), so something has to be there
                    out.push_str("<mtext>");
                    escape(&collapse_whitespace(&text), false, out);
                    out.push_str("</mtext>");
                }
            }
            _ => {}
        }
    }
}

fn is_kept(node: &DomRef, element: &ElementData) -> bool {
    // the content that CSS generates is not in the source
    if element.name.ns == ns!() {
        return false;
    }
    if element.name.ns == ns!(mathml) {
        match &*element.name.local {
            "annotation" => return attribute(element, "src").is_none(),
            "annotation-xml" => return attribute(element, "src").is_none() && is_mathml_only(node),
            _ => {}
        }
    }
    // (nothing in an annotation has a box)
    node.layout_entity.get().is_some() || in_annotation(node)
}

fn in_annotation(node: &DomRef) -> bool {
    let mut ancestor = node.parent();
    while let Some(node) = ancestor {
        if let ParsedData::Element(element) = &node.html_data {
            match &*element.name.local {
                "annotation-xml" => return true,
                "math" => return false,
                _ => {}
            }
        }
        ancestor = node.parent();
    }
    false
}

/// Whether all elements in `node` are MathML.
fn is_mathml_only(node: &DomRef) -> bool {
    TreeLinked::children(node).all(|child| match &child.html_data {
        ParsedData::Element(element) => element.name.ns == ns!(mathml) && is_mathml_only(&child),
        _ => true,
    })
}

/// The text of HTML or SVG in a formula.
fn foreign_text(node: &DomRef, out: &mut String) {
    match &node.html_data {
        ParsedData::Text(text) => out.push_str(&text.borrow()),
        ParsedData::Element(element) => {
            if element.name.ns == ns!() || node.layout_entity.get().is_none() {
                return;
            }
            if &*element.name.local == "img" {
                out.push_str(&attribute(element, "alt").unwrap_or_default());
            }
            for child in TreeLinked::children(node) {
                foreign_text(&child, out);
            }
        }
        _ => {}
    }
}

/// The name that an attribute is written with, or `None` if it is left out.
fn kept_attribute(name: &QualName, value: &str) -> Option<String> {
    let local = &*name.local;
    if name.ns == ns!(xml) {
        return matches!(local, "lang" | "space" | "base").then(|| format!("xml:{local}"));
    }
    if name.ns != ns!() || !is_xml_name(local) {
        return None;
    }
    let lower = local.to_ascii_lowercase();
    if matches!(&*lower, "class" | "style" | "src" | "altimg" | "nonce" | "tabindex" | "autofocus" | "xmlns")
        || lower.starts_with("data-")
        || lower.starts_with("on")
    {
        return None;
    }
    if lower == "href" {
        // browsers ignore whitespace and controls in the scheme
        let url: String = value.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
        let scheme = url.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase());
        if matches!(scheme.as_deref(), Some("javascript" | "data" | "vbscript")) {
            return None;
        }
    }
    Some(local.to_owned())
}

/// Whether `name` is a name without a prefix in XML. The HTML parser makes names that are not
/// (`<mi a"b=c>`). Names that MathML does not have (outside ASCII) are not taken either.
fn is_xml_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Escapes text for XML 1.0; the characters that XML cannot have are dropped.
fn escape(text: &str, in_attribute: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if in_attribute => out.push_str("&quot;"),
            // these would be normalized by the parser
            '\t' | '\n' if in_attribute => out.push_str(&format!("&#{};", c as u32)),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            '\0'..='\x1f' | '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}
