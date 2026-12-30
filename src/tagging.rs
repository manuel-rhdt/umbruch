//! Tagged PDF: the logical structure of the document (ISO 32000-1, 14.7 and 14.8).
//!
//! The input is HTML, so the structure is already there: the structure tree is the DOM with
//! every element mapped to a standard PDF structure type (`p` → `P`, `ul` → `L`, `th` → `TH`,
//! ...). Elements without a PDF counterpart (`span`, `em`, ...) are transparent: their content
//! belongs to the nearest mapped ancestor.
//!
//! The tree is built once after box construction ([`StructureTree::build`]). It assigns a
//! *content slot* to every piece of the DOM that paints something: text nodes, the markers of
//! list items and `<math>` elements. The code that paints this content wraps it in
//! [`TextOperator::BeginTag`](crate::layout::components::TextOperator::BeginTag) with the slot
//! and the logical offset of the content in it. While the PDF is written, [`TagRecorder`] turns
//! every tag into a marked-content sequence with an MCID and finally writes the structure
//! elements, whose children are sorted by slot and offset: the reading order of the structure
//! tree is the logical order of the DOM, whatever order the content has on the page (bidi
//! reordering, page margin boxes, z-index).
//!
//! In PDF 2.0 the MathML of a formula is a file that is associated with its `Formula` element
//! ([`mathml_source`]), so that readers have more than the linear text of `/Alt`. Links, bookmarks
//! and named destinations lead to structure elements there ([`StructTarget`],
//! [`TagRecorder::destination`]) and not only to points on pages. It also has rules about which
//! element may contain which, and the tree is changed to follow them when it is written ([`pdf2`]).
//!
//! A link to a place in the document is a `Reference`. What it leads to can be a note or an entry of a
//! bibliography, which HTML has no elements for: the roles of DPUB-ARIA say so ([`Citations`]).

mod linear_math;
mod mathml_source;
mod pdf2;

use std::collections::{HashMap, HashSet};

use html5ever::{LocalName, QualName, ns};
use lemon_pdf::annotation::Annotation;
use lemon_pdf::conformance::Feature;
use lemon_pdf::file_spec::{AfRelationship, AssociatedFileOptions, AssociatedFileRef};
use lemon_pdf::form::FormReference;
use lemon_pdf::object::{ByteString, IndirectReference, Name, TextString};
use lemon_pdf::structure_tree::{
    AttributeObject, AttributeOwner, AttributeValue, MarkedContentReference, Namespace, NumberTree, ObjectReference,
    ParentTreeEntry, StructElem, StructKid, StructParent, StructTreeRoot, StructType, StructureIdTree,
};
use lemon_pdf::{DocumentContext, Page};
use specs::{Entity, Join, World, WorldExt};

use crate::layout::components::{FootnoteCall, ImageBox, TextRun};

use crate::parser::{ElementData, ParsedData};
use crate::style::properties::computed::ComputedValues;
use crate::style::properties::specified::{Display, ListStyleType};
use crate::tree::{DomRef, NodeData, TreeLinked};

/// The index of a node of the [`StructureTree`].
pub type StructNodeId = u32;

/// Marks the content that follows as (part of) a content slot of the structure tree.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ContentTag {
    /// The structure node that the content belongs to.
    pub node: StructNodeId,
    /// The content slot (a text node, a list marker, a formula) inside the node.
    pub slot: u32,
    /// The logical position of the content inside its slot (a byte offset into the text of a
    /// text node). Marked-content sequences of a slot are ordered by it.
    pub offset: u32,
}

/// A child of a structure node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kid {
    Node(StructNodeId),
    /// The content of a content slot: all marked-content sequences tagged with it.
    Content(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructNode {
    /// The standard structure type, like `P` or `TH`.
    pub role: &'static str,
    pub parent: Option<StructNodeId>,
    /// The children in document order.
    pub kids: Vec<Kid>,
    /// The language, if it differs from the language of the parent.
    pub lang: Option<String>,
    /// The alternate description (`/Alt`).
    pub alt: Option<String>,
    /// The expansion of an abbreviation (`/E`).
    pub expansion: Option<String>,
    /// The structure attributes as `(owner, key, value)`.
    pub attributes: Vec<(&'static str, &'static str, AttributeValue)>,
    /// The text of a `Link`, the description of its annotations.
    pub link_text: Option<String>,
    /// The MathML of a `Formula` that is a `<math>` element, as an XML document.
    pub mathml: Option<String>,
    /// Whether a `Link` only leads back to where the reader comes from (`role="doc-backlink"`).
    pub is_backlink: bool,
    /// The `Reference` of the call, if this is the body of a footnote.
    pub footnote_call: Option<StructNodeId>,
    /// The kind of the note (the `NoteType` of PDF 2.0), if this is one.
    pub note_type: Option<&'static str>,
    /// Whether an `L` is an ordered list (`<ol>`).
    pub is_ordered: bool,
}

impl StructNode {
    /// Whether the node only says something that PDF 1.7 has no words for. What is in it belongs to
    /// the parent in that version.
    fn is_only_for_pdf2(&self) -> bool {
        let is_position = |attribute: &(&str, &str, AttributeValue)| attribute.1 == "TextPosition";
        (matches!(self.role, "Em" | "Strong") || self.attributes.iter().any(is_position))
            && self.lang.is_none()
            && self.footnote_call.is_none()
    }

    fn new(role: &'static str, parent: Option<StructNodeId>) -> Self {
        StructNode {
            role,
            parent,
            kids: vec![],
            lang: None,
            alt: None,
            expansion: None,
            attributes: vec![],
            link_text: None,
            mathml: None,
            is_backlink: false,
            footnote_call: None,
            note_type: None,
            is_ordered: false,
        }
    }
}

/// The place of an element of the document in the structure tree: what a destination leads to.
///
/// The element need not have a node (a `<span>`) or not one with content (an empty `<a id>`), so
/// which structure element it is depends on what is painted: see [`TagRecorder::destination`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructTarget {
    /// The node of the element, or the node that has its first content. For an element without
    /// content this is the node it is in or, between blocks, the next one (which may not exist).
    node: StructNodeId,
    /// A node around it, for when neither `node` nor what follows it is in the file.
    parent: StructNodeId,
}

impl StructTarget {
    /// The whole document.
    pub const DOCUMENT: StructTarget = StructTarget { node: 0, parent: 0 };
}

/// The logical structure of the document. Node 0 is the `Document` element.
#[derive(Debug, Clone, Default)]
pub struct StructureTree {
    pub nodes: Vec<StructNode>,
    /// The content slot of every entity that paints content: `(node, slot)`, by entity id.
    content: HashMap<u32, (StructNodeId, u32)>,
    /// The `Link` node of every hyperlink entity, by entity id.
    links: HashMap<u32, StructNodeId>,
    /// The place of every element with a box, by entity id.
    targets: HashMap<u32, StructTarget>,
    /// The language of the document (the `lang` of the root element).
    pub lang: Option<String>,
    /// What the `<title>` and the `<meta>` elements say.
    pub metadata: lemon_pdf::metadata::DocumentMetadata,
    next_slot: u32,
    /// Whether the text has characters of the private use area.
    has_private_use: bool,
}

/// What an element becomes in the structure tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mapping {
    /// The element and its content are not part of the structure (`<head>`, `aria-hidden`):
    /// content that is painted anyway becomes an artifact.
    Skip,
    /// The content of the element belongs to the parent.
    Transparent,
    Role(&'static str),
}

/// Structure types that group block-level elements. Text directly inside them is wrapped in an
/// implicit `P`.
fn is_grouping(role: &str) -> bool {
    matches!(
        role,
        "Document" | "Part" | "Art" | "Sect" | "Div" | "BlockQuote" | "NonStruct" | "TOC"
    )
}

/// The structure types of the parts of a table that are kept even if they are empty, so that
/// the table stays regular.
fn is_table_part(role: &str) -> bool {
    matches!(role, "TR" | "TH" | "TD" | "THead" | "TBody" | "TFoot")
}

/// The structure types that only the namespace of PDF 2.0 has. The `Document` is in it because
/// PDF/UA-2 wants that (8.2.5.2).
fn needs_pdf2_namespace(role: &str) -> bool {
    matches!(role, "Document" | "Aside" | "FENote" | "H7" | "Em" | "Strong")
}

/// The structure type of a role.
fn struct_type(role: &'static str) -> StructType {
    match role {
        "Document" => StructType::Document,
        "Part" => StructType::Part,
        "Art" => StructType::Art,
        "Sect" => StructType::Sect,
        "Div" => StructType::Div,
        "BlockQuote" => StructType::BlockQuote,
        "Caption" => StructType::Caption,
        "NonStruct" => StructType::NonStruct,
        "P" => StructType::P,
        "H" => StructType::H,
        "H1" => StructType::H1,
        "H2" => StructType::H2,
        "H3" => StructType::H3,
        "H4" => StructType::H4,
        "H5" => StructType::H5,
        "H6" => StructType::H6,
        "L" => StructType::L,
        "LI" => StructType::LI,
        "Lbl" => StructType::Lbl,
        "LBody" => StructType::LBody,
        "Table" => StructType::Table,
        "TR" => StructType::TR,
        "TH" => StructType::TH,
        "TD" => StructType::TD,
        "THead" => StructType::THead,
        "TBody" => StructType::TBody,
        "TFoot" => StructType::TFoot,
        "Span" => StructType::Span,
        "Quote" => StructType::Quote,
        "Note" => StructType::Note,
        "Reference" => StructType::Reference,
        "BibEntry" => StructType::BibEntry,
        "Code" => StructType::Code,
        "Link" => StructType::Link,
        "Figure" => StructType::Figure,
        "Formula" => StructType::Formula,
        // (of PDF 2.0)
        "Aside" => StructType::Aside,
        "FENote" => StructType::FENote,
        "Em" => StructType::Em,
        "Strong" => StructType::Strong,
        "H7" => StructType::Hn(7),
        other => StructType::Other(Name::from(other)),
    }
}

pub(crate) fn attribute(element: &ElementData, name: &str) -> Option<String> {
    element
        .attributes
        .borrow()
        .get(&QualName::new(None, ns!(), LocalName::from(name)))
        .map(|attribute| attribute.value.to_string())
}

/// The first `role` of the element, which is the one that counts.
fn aria_role(element: &ElementData) -> Option<String> {
    attribute(element, "role")?.split_whitespace().next().map(str::to_owned)
}

fn has_role(element: &ElementData, names: &[&str]) -> bool {
    aria_role(element).is_some_and(|role| names.contains(&&*role))
}

fn heading(level: usize) -> &'static str {
    ["H1", "H2", "H3", "H4", "H5", "H6"]
        .get(level.wrapping_sub(1))
        .copied()
        .unwrap_or("H")
}

/// Maps an ARIA `role` to a structure type, if the role has an equivalent.
fn map_aria_role(role: &str, element: &ElementData) -> Option<Mapping> {
    Some(match role {
        "presentation" | "none" => Mapping::Transparent,
        "heading" => {
            let level = attribute(element, "aria-level")
                .and_then(|level| level.trim().parse().ok())
                .unwrap_or(2);
            Mapping::Role(heading(level))
        }
        "paragraph" => Mapping::Role("P"),
        "list" => Mapping::Role("L"),
        "listitem" => Mapping::Role("LI"),
        "table" | "grid" => Mapping::Role("Table"),
        "row" => Mapping::Role("TR"),
        "cell" | "gridcell" => Mapping::Role("TD"),
        "columnheader" | "rowheader" => Mapping::Role("TH"),
        "link" => Mapping::Role("Link"),
        "math" => Mapping::Role("Formula"),
        "blockquote" => Mapping::Role("BlockQuote"),
        "note" => Mapping::Role("Note"),
        "code" => Mapping::Role("Code"),
        "emphasis" => Mapping::Role("Em"),
        "strong" => Mapping::Role("Strong"),
        "subscript" => Mapping::Role(SUBSCRIPT),
        "superscript" => Mapping::Role(SUPERSCRIPT),
        "caption" => Mapping::Role("Caption"),
        "article" => Mapping::Role("Art"),
        "main" => Mapping::Role("Art"),
        "region" | "navigation" | "complementary" | "banner" | "contentinfo" => {
            Mapping::Role("Sect")
        }
        // DPUB-ARIA: a table of contents (ISO 32000-1, 14.8.4.3: `TOC`, whose items are `TOCI`)
        "doc-toc" => Mapping::Role("TOC"),
        _ => return None,
    })
}

/// What `<sub>` and `<sup>` are mapped to: a `Span` with a `TextPosition`. (The structure type `Sub`
/// of PDF 2.0 is something else, a part of a block.)
const SUBSCRIPT: &str = "subscript";
const SUPERSCRIPT: &str = "superscript";

/// Whether the role is one that says something about a stretch of text and is only written to PDF 2.0.
fn is_text_level(role: &str) -> bool {
    matches!(role, "Em" | "Strong" | SUBSCRIPT | SUPERSCRIPT)
}

/// `is_image`: whether the box of the element shows an image.
fn map_element(element: &ElementData, style: &ComputedValues, is_image: bool) -> Mapping {
    if attribute(element, "aria-hidden").is_some_and(|hidden| hidden.trim() == "true") {
        return Mapping::Skip;
    }
    if let Some(mapping) = aria_role(element)
        .and_then(|role| map_aria_role(&role, element))
        // (`role="none"` does not count for what can be focused)
        .filter(|mapping| *mapping != Mapping::Transparent || !mapping_is_link(element, style))
    {
        return mapping;
    }
    map_element_name(element, style, is_image)
}

/// What an element is without a `role`.
fn map_element_name(element: &ElementData, style: &ComputedValues, is_image: bool) -> Mapping {
    let name = &element.name;
    if name.ns == ns!(mathml) {
        return if &*name.local == "math" {
            Mapping::Role("Formula")
        } else {
            Mapping::Transparent
        };
    }
    if name.ns == ns!(svg) && &*name.local == "svg" && is_image {
        return Mapping::Role("Figure");
    }
    if name.ns != ns!(html) {
        return Mapping::Transparent;
    }

    let role = match &*name.local {
        "head" | "title" | "script" | "style" | "template" | "meta" | "link" | "noscript"
        | "hr" | "br" | "col" | "colgroup" => return Mapping::Skip,
        // the root of the document is the `Document` element
        "html" | "body" => return Mapping::Transparent,
        "main" | "article" => "Art",
        "section" | "nav" | "aside" | "header" | "footer" => "Sect",
        "div" | "address" | "figure" | "hgroup" | "dl" | "dt" | "dd" | "details" | "summary"
        | "fieldset" => "Div",
        "p" | "pre" => "P",
        "h1" => "H1",
        "h2" => "H2",
        "h3" => "H3",
        "h4" => "H4",
        "h5" => "H5",
        "h6" => "H6",
        "blockquote" => "BlockQuote",
        "ul" | "ol" | "menu" => "L",
        "li" => "LI",
        "table" => "Table",
        "thead" => "THead",
        "tbody" => "TBody",
        "tfoot" => "TFoot",
        "tr" => "TR",
        "th" => "TH",
        "td" => "TD",
        "caption" | "figcaption" | "legend" => "Caption",
        "a" if attribute(element, "href").is_some() => "Link",
        "code" | "kbd" | "samp" => "Code",
        "q" => "Quote",
        "em" => "Em",
        "strong" => "Strong",
        "sub" => SUBSCRIPT,
        "sup" => SUPERSCRIPT,
        "abbr" if attribute(element, "title").is_some() => "Span",
        "img" => "Figure",
        "object" | "embed" | "video" if is_image => "Figure",
        _ => {
            // elements that are only presentational (`span`, `i`, `b`, ...) and unknown
            // inline elements belong to their parent, unknown blocks are divisions
            return if style.box_.display.is_block_level() {
                Mapping::Role("Div")
            } else {
                Mapping::Transparent
            };
        }
    };
    Mapping::Role(role)
}

/// Whether the element is a link (`<a href>`, or with the role `link`).
fn mapping_is_link(element: &ElementData, _style: &ComputedValues) -> bool {
    (&*element.name.local == "a" && attribute(element, "href").is_some())
        || has_role(element, &["link"])
}

fn list_numbering(list_style_type: &ListStyleType) -> &'static str {
    match list_style_type {
        ListStyleType::Disc => "Disc",
        ListStyleType::Circle => "Circle",
        ListStyleType::Square => "Square",
        ListStyleType::Decimal => "Decimal",
        ListStyleType::LowerAlpha => "LowerAlpha",
        ListStyleType::UpperAlpha => "UpperAlpha",
        ListStyleType::LowerRoman => "LowerRoman",
        ListStyleType::UpperRoman => "UpperRoman",
        // (a text is not a numbering)
        ListStyleType::None | ListStyleType::String(_) | ListStyleType::Custom(_) => "None",
    }
}

fn element_name(node: &DomRef) -> Option<String> {
    match &node.html_data {
        ParsedData::Element(element) => Some(element.name.local.to_string()),
        _ => None,
    }
}

/// The scope of a table header cell: from its `scope` attribute, or `Column` if its row has
/// only header cells and `Row` otherwise.
fn header_scope(node: &DomRef, element: &ElementData) -> &'static str {
    match attribute(element, "scope").as_deref().map(str::trim) {
        Some("row") | Some("rowgroup") => return "Row",
        Some("col") | Some("colgroup") => return "Column",
        _ => {}
    }
    let only_headers = node.parent().is_none_or(|row| {
        TreeLinked::children(&row)
            .filter_map(|cell| element_name(&cell))
            .all(|name| name == "th")
    });
    if only_headers { "Column" } else { "Row" }
}

/// The text content of a DOM subtree.
pub(crate) fn text_content(node: &DomRef, out: &mut String) {
    if let ParsedData::Text(text) = &node.html_data {
        out.push_str(&text.borrow());
    }
    for child in TreeLinked::children(node) {
        text_content(&child, out);
    }
}

pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text alternative of an image: `alt`, or for the elements that do not have this attribute
/// `aria-label`, the fallback content of an `<object>`, or `title`.
fn figure_alt(node: &DomRef, element: &ElementData) -> Option<String> {
    let tag = &*element.name.local;
    if tag == "svg" {
        let title = TreeLinked::children(node).find(|child| element_name(child).as_deref() == Some("title"))?;
        let mut text = String::new();
        text_content(&title, &mut text);
        return Some(collapse_whitespace(&text)).filter(|text| !text.is_empty());
    }
    if !matches!(tag, "object" | "embed" | "video") {
        return attribute(element, "alt");
    }
    let given = |text: String| Some(collapse_whitespace(&text)).filter(|text| !text.is_empty());
    let fallback = || {
        let mut text = String::new();
        if tag == "object" {
            text_content(node, &mut text);
        }
        given(text)
    };
    attribute(element, "aria-label").and_then(given).or_else(fallback).or_else(|| attribute(element, "title").and_then(given))
}

/// The alternate description of a `<math>` element: its `alttext`, else a TeX annotation,
/// else a linear form of the MathML that keeps its structure ([`linear_math`]).
fn formula_alt(node: &DomRef, element: &ElementData) -> String {
    if element.name.ns != ns!(mathml) {
        // HTML with `role="math"`
        let label = attribute(element, "aria-label").map(|label| collapse_whitespace(&label));
        return label.filter(|label| !label.is_empty()).unwrap_or_else(|| {
            let mut text = String::new();
            text_content(node, &mut text);
            collapse_whitespace(&text)
        });
    }
    if let Some(alt) = attribute(element, "alttext").filter(|alt| !alt.trim().is_empty()) {
        return alt;
    }
    fn find_annotation(node: &DomRef) -> Option<String> {
        if let ParsedData::Element(element) = &node.html_data {
            if &*element.name.local == "annotation"
                && attribute(element, "encoding").is_some_and(|encoding| encoding.contains("tex"))
            {
                let mut text = String::new();
                text_content(node, &mut text);
                return Some(text.trim().to_owned());
            }
        }
        TreeLinked::children(node).find_map(|child| find_annotation(&child))
    }
    if let Some(tex) = find_annotation(node) {
        return tex;
    }
    linear_math::linearize(node)
}

/// Whether nothing but the font says what the character means.
fn is_private_use(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
}

/// The text of an element for a reader that does not see it: blocks are apart from each other, and
/// what is hidden is not in it.
fn visible_text(node: &DomRef, out: &mut String) {
    match &node.html_data {
        ParsedData::Text(text) => out.push_str(&text.borrow()),
        ParsedData::Element(element) => {
            let display = NodeData::style(node).map(|style| style.box_.display);
            if display == Some(Display::None) || attribute(element, "aria-hidden").is_some_and(|hidden| hidden.trim() == "true") {
                return;
            }
            let space = if display.is_some_and(|display| display.is_block_level()) { " " } else { "" };
            out.push_str(space);
            for child in TreeLinked::children(node) {
                visible_text(&child, out);
            }
            out.push_str(space);
        }
        _ => {}
    }
}

/// The elements that links in the document lead to, and what the DPUB-ARIA roles of the links say
/// about them. The entries of a bibliography and the notes need no role of their own: it is deprecated
/// for those in lists.
#[derive(Default)]
struct Citations {
    /// The elements with an `id`.
    elements: HashMap<String, DomRef>,
    /// The targets of `role="doc-biblioref"`, by `id`.
    entries: HashSet<String>,
    /// The targets of `role="doc-noteref"`, by `id`.
    notes: HashSet<String>,
}

impl Citations {
    fn collect(&mut self, node: &DomRef) {
        if let ParsedData::Element(element) = &node.html_data {
            if let Some(id) = attribute(element, "id") {
                self.elements.entry(id).or_insert_with(|| node.clone());
            }
            if let Some(id) = link_fragment(element) {
                match aria_role(element).as_deref() {
                    Some("doc-biblioref") => _ = self.entries.insert(id),
                    Some("doc-noteref") => _ = self.notes.insert(id),
                    _ => {}
                }
            }
        }
        for child in TreeLinked::children(node) {
            self.collect(&child);
        }
    }

    /// The element of the document that the link `element` leads to.
    fn target(&self, element: &ElementData) -> Option<&DomRef> {
        self.elements.get(&link_fragment(element)?)
    }

    /// Whether the element is an entry of a bibliography.
    fn is_entry(&self, element: &ElementData) -> bool {
        has_role(element, &["doc-biblioentry"]) || attribute(element, "id").is_some_and(|id| self.entries.contains(&id))
    }

    /// The `NoteType` of the element, if it is a note.
    fn note_type(&self, node: &DomRef, element: &ElementData) -> Option<&'static str> {
        let role = aria_role(element);
        match role.as_deref() {
            Some("doc-footnote") => return Some("Footnote"),
            Some("doc-endnote") => return Some("Endnote"),
            _ => {}
        }
        attribute(element, "id").filter(|id| self.notes.contains(id))?;
        let mut around = node.parent();
        while let Some(node) = around {
            if let ParsedData::Element(element) = &node.html_data
                && has_role(element, &["doc-endnotes"])
            {
                return Some("Endnote");
            }
            around = node.parent();
        }
        Some("None")
    }
}

/// The `id` that an `<a href="#id">` leads to.
fn link_fragment(element: &ElementData) -> Option<String> {
    if &*element.name.local != "a" {
        return None;
    }
    attribute(element, "href")?.strip_prefix('#').filter(|id| !id.is_empty()).map(str::to_owned)
}

struct Builder {
    tree: StructureTree,
    citations: Citations,
    /// The open implicit paragraph of every grouping node.
    implicit_paragraphs: HashMap<StructNodeId, StructNodeId>,
    /// Visible generated calls, keyed by their footnote body.
    footnote_calls: HashMap<Entity, Entity>,
    /// The boxes that show an image.
    images: HashSet<Entity>,
    /// The node of every content slot.
    slot_nodes: Vec<StructNodeId>,
}

impl Builder {
    /// Records where `entity`, an element in `parent`, is in the tree.
    fn add_target(&mut self, entity: Option<Entity>, node: StructNodeId, parent: StructNodeId) {
        if let Some(entity) = entity {
            self.tree.targets.insert(entity.id(), StructTarget { node, parent });
        }
    }

    /// The node for an element in `parent` that has no node and no content: the one that inline
    /// content would go into here or, between blocks, the next one.
    fn adjacent_node(&self, parent: StructNodeId) -> StructNodeId {
        if !is_grouping(self.tree.nodes[parent as usize].role) {
            return parent;
        }
        self.implicit_paragraphs.get(&parent).copied().unwrap_or(self.tree.nodes.len() as StructNodeId)
    }

    fn add_node(&mut self, parent: StructNodeId, role: &'static str, inline: bool) -> StructNodeId {
        let parent = if inline {
            self.inline_parent(parent)
        } else {
            self.implicit_paragraphs.remove(&parent);
            parent
        };
        let id = self.tree.nodes.len() as StructNodeId;
        self.tree.nodes.push(StructNode::new(role, Some(parent)));
        self.tree.nodes[parent as usize].kids.push(Kid::Node(id));
        id
    }

    /// The node that inline content of `parent` goes into: `parent` itself or the implicit
    /// paragraph of a grouping element.
    fn inline_parent(&mut self, parent: StructNodeId) -> StructNodeId {
        if !is_grouping(self.tree.nodes[parent as usize].role) {
            return parent;
        }
        if let Some(&paragraph) = self.implicit_paragraphs.get(&parent) {
            return paragraph;
        }
        let paragraph = self.add_node(parent, "P", false);
        self.implicit_paragraphs.insert(parent, paragraph);
        paragraph
    }

    /// Adds a content slot for the content that `entity` paints.
    fn add_content(&mut self, node: StructNodeId, entity: Entity) {
        let slot = self.tree.next_slot;
        self.tree.next_slot += 1;
        self.tree.nodes[node as usize].kids.push(Kid::Content(slot));
        self.tree.content.insert(entity.id(), (node, slot));
        self.slot_nodes.push(node);
    }

    /// Whether there is a block in `dom`. The body of a footnote only counts if `with_footnotes`.
    fn has_block(&self, dom: &DomRef, with_footnotes: bool) -> bool {
        TreeLinked::children(dom).any(|child| {
            matches!(child.html_data, ParsedData::Element(_))
                && (with_footnotes || !child.layout_entity.get().is_some_and(|entity| self.footnote_calls.contains_key(&entity.0)))
                && (NodeData::style(&child).is_some_and(|style| style.box_.display.is_block_level()) || self.has_block(&child, with_footnotes))
        })
    }

    fn walk(&mut self, dom: &DomRef, parent: StructNodeId, lang: &str, link: Option<StructNodeId>) {
        let entity = dom.layout_entity.get().map(|entity| entity.0);
        match &dom.html_data {
            ParsedData::Text(text) => {
                let Some(entity) = entity else {
                    return;
                };
                let blank = text.borrow().trim().is_empty();
                // whitespace between blocks is not content
                if blank
                    && is_grouping(self.tree.nodes[parent as usize].role)
                    && !self.implicit_paragraphs.contains_key(&parent)
                {
                    return;
                }
                let node = self.inline_parent(parent);
                self.add_content(node, entity);
                self.tree.has_private_use |= text.borrow().contains(is_private_use);
                if let Some(link) = link {
                    self.tree.links.insert(entity.id(), link);
                }
            }
            ParsedData::Element(element) => {
                // elements without a box (`display: none`) paint nothing, unless only the content
                // has boxes
                let has_contents = entity.is_none()
                    && NodeData::style(dom).is_some_and(|style| style.box_.display == Display::Contents);
                if entity.is_none() && !has_contents {
                    return;
                }
                // the line break of a `<br>` is content of the text that it is in
                let parent_role = self.tree.nodes[parent as usize].role;
                if let Some(entity) = entity
                    && element.name.ns == ns!(html)
                    && &*element.name.local == "br"
                    && (self.implicit_paragraphs.contains_key(&parent)
                        || !(is_grouping(parent_role) || matches!(parent_role, "L" | "TOC" | "Table" | "THead" | "TBody" | "TFoot" | "TR")))
                {
                    let node = self.inline_parent(parent);
                    self.add_content(node, entity);
                    self.add_target(Some(entity), node, parent);
                    return;
                }
                // (an image or an `inline-block` in a link is an area of the link of its own)
                if let (Some(entity), Some(link)) = (entity, link) {
                    self.tree.links.insert(entity.id(), link);
                }
                let style = NodeData::style(dom).unwrap_or_default();
                let element_lang = style
                    .font
                    .lang
                    .tag()
                    .filter(|tag| is_language_tag(tag))
                    .unwrap_or("")
                    .to_owned();
                let lang_changed = element_lang != lang;
                let mut inline = !style.box_.display.is_block_level();

                let mut footnote_call = None;
                let is_image = entity.is_some_and(|entity| self.images.contains(&entity));
                let mut mapping = map_element(element, &style, is_image);
                if mapping != Mapping::Skip && parent_role == "L" && has_role(element, &["doc-biblioentry", "doc-endnote"]) {
                    // (these are list items in DPUB-ARIA)
                    mapping = Mapping::Role("LI");
                }
                if let Mapping::Role(role) = mapping
                    && is_text_level(role)
                    && (!inline
                        // (these have rules of their own for what is directly in them)
                        || matches!(parent_role, "L" | "TOC" | "TOCI" | "Table" | "THead" | "TBody" | "TFoot" | "TR")
                        // (between blocks, a footnote is next to the paragraph of its call)
                        || self.has_block(dom, is_grouping(parent_role)))
                {
                    // it is not about a stretch of text (a `<ul role="strong">` is a list)
                    mapping = match map_element_name(element, &style, is_image) {
                        Mapping::Role(role) if is_text_level(role) => {
                            if inline { Mapping::Transparent } else { Mapping::Role("Div") }
                        }
                        mapping => mapping,
                    };
                }
                if mapping != Mapping::Skip
                    && let Some(&call) = entity.and_then(|body| self.footnote_calls.get(&body))
                {
                    let reference = self.add_node(parent, "Reference", true);
                    let call_link = self.add_node(reference, "Link", true);
                    self.add_content(call_link, call);
                    self.tree.links.insert(call.id(), call_link);
                    footnote_call = Some(reference);
                }
                if mapping == Mapping::Transparent && lang_changed {
                    // a change of language needs an element to carry it
                    mapping = Mapping::Role(if inline { "Span" } else { "Div" });
                }
                if has_contents {
                    // the display does not say it, so it is what the element usually is
                    inline = matches!(mapping, Mapping::Transparent | Mapping::Role("Link" | "Code" | "Quote" | "Span" | "Figure" | "Formula" | "Em" | "Strong" | SUBSCRIPT | SUPERSCRIPT));
                }
                let role = match mapping {
                    Mapping::Skip => {
                        self.add_target(entity, self.adjacent_node(parent), parent);
                        return;
                    }
                    Mapping::Transparent => {
                        let first_slot = self.slot_nodes.len();
                        for child in TreeLinked::children(dom) {
                            self.walk(&child, parent, lang, link);
                        }
                        let node = self.slot_nodes.get(first_slot).copied().unwrap_or_else(|| self.adjacent_node(parent));
                        self.add_target(entity, node, parent);
                        return;
                    }
                    Mapping::Role(role) => role,
                };

                // The parts of a table of contents: `<li>` is a `TOCI`, a list directly in the
                // table is not a structure element, and one in an item is a `TOC` of its own
                // after the item (the list of its sub-entries); a link in an item is a
                // `Reference` that holds the `Link`.
                let parent_role = self.tree.nodes[parent as usize].role;
                let mut role = role;
                if parent_role == "TOC" {
                    match role {
                        "L" => {
                            self.add_target(entity, parent, parent);
                            for child in TreeLinked::children(dom) {
                                self.walk(&child, parent, &element_lang, link);
                            }
                            return;
                        }
                        "LI" => role = "TOCI",
                        // (the entries of a table of contents that is not a list)
                        "P" | "Div" => role = "TOCI",
                        "Link" if !inline => role = "TOCI",
                        _ => {}
                    }
                } else if parent_role == "TOCI" && role == "L" {
                    let table = self.tree.nodes[parent as usize].parent.unwrap_or(0);
                    let nested = self.add_node(table, "TOC", false);
                    self.add_target(entity, nested, table);
                    for child in TreeLinked::children(dom) {
                        self.walk(&child, nested, &element_lang, link);
                    }
                    return;
                }
                if role == "Link" && parent_role == "TOCI" {
                    // the link in an item: `Reference` > `Link`
                    let reference = self.add_node(parent, "Reference", true);
                    let link_node = self.add_node(reference, "Link", true);
                    self.add_target(entity, link_node, parent);
                    if lang_changed && !element_lang.is_empty() {
                        self.tree.nodes[link_node as usize].lang = Some(element_lang.clone());
                    }
                    self.describe(link_node, dom, element, &style);
                    for child in TreeLinked::children(dom) {
                        self.walk(&child, link_node, &element_lang, Some(link_node));
                    }
                    return;
                }
                let is_link = mapping_is_link(element, &style);
                let position = match role {
                    SUBSCRIPT => Some("Sub"),
                    SUPERSCRIPT => Some("Sup"),
                    _ => None,
                };
                let role = if position.is_some() { "Span" } else { role };
                // a link in the text to another place of the document
                let is_reference = role == "Link"
                    && inline
                    && !matches!(parent_role, "L" | "TOC" | "Table" | "THead" | "TBody" | "TFoot" | "TR" | "Reference")
                    && !has_role(element, &["doc-backlink"])
                    && self.citations.target(element).is_some();
                let around = if is_reference { self.add_node(parent, "Reference", true) } else { parent };
                let node = self.add_node(around, role, inline);
                self.add_target(entity, node, parent);
                if let Some(position) = position {
                    let value = AttributeValue::Name(Name::from(position));
                    self.tree.nodes[node as usize].attributes.push(("Layout", "TextPosition", value));
                }
                let note_type = match footnote_call {
                    Some(_) => Some("Footnote"),
                    None => self.citations.note_type(dom, element),
                };
                self.tree.nodes[node as usize].footnote_call = footnote_call;
                self.tree.nodes[node as usize].note_type = note_type;
                if lang_changed && !element_lang.is_empty() {
                    self.tree.nodes[node as usize].lang = Some(element_lang.clone());
                }
                if role == "TOCI" {
                    // the marker of a list item is its label
                    if &*element.name.local == "li" {
                        let marker = style.appearance.list_style_type.has_marker();
                        if let (true, Some(entity)) = (marker, entity) {
                            let label = self.add_node(node, "Lbl", false);
                            self.add_content(label, entity);
                        }
                    }
                    // a link that is the item (`<a>` as a block in the table) or is in it
                    if is_link && !matches!(&*element.name.local, "li") {
                        let reference = self.add_node(node, "Reference", true);
                        let link_node = self.add_node(reference, "Link", true);
                        self.describe(link_node, dom, element, &style);
                        for child in TreeLinked::children(dom) {
                            self.walk(&child, link_node, &element_lang, Some(link_node));
                        }
                        return;
                    }
                    for child in TreeLinked::children(dom) {
                        self.walk(&child, node, &element_lang, link);
                    }
                    return;
                }
                self.describe(node, dom, element, &style);
                if let (true, Some(entity)) = (role == "Link", entity) {
                    self.tree.links.insert(entity.id(), node);
                }

                match role {
                    "Figure" if entity.is_some_and(|entity| self.images.contains(&entity)) => {
                        // an image with an empty text alternative is a decoration
                        let alt = self.tree.nodes[node as usize].alt.as_deref();
                        if let (Some(entity), true) = (entity, alt.is_none_or(|alt| !alt.trim().is_empty())) {
                            self.add_content(node, entity);
                        }
                        return;
                    }
                    "Formula" if element.name.ns == ns!(mathml) => {
                        // the formula is painted as a whole
                        if let Some(entity) = entity {
                            self.add_content(node, entity);
                        }
                        return;
                    }
                    "LI" => {
                        let marker = style.appearance.list_style_type.has_marker();
                        if let (true, Some(entity)) = (marker, entity) {
                            let label = self.add_node(node, "Lbl", false);
                            self.add_content(label, entity);
                        }
                        let mut body = self.add_node(node, "LBody", false);
                        if note_type.is_some() && footnote_call.is_none() {
                            // the note is in the item, and what leads to the item leads to the note
                            body = self.add_node(body, "Div", false);
                            self.tree.nodes[body as usize].note_type = self.tree.nodes[node as usize].note_type.take();
                            self.add_target(entity, body, parent);
                        } else if self.citations.is_entry(element) {
                            body = self.add_node(body, "BibEntry", true);
                        }
                        let (body, link) = self.link_in(body, role, dom, element, &style, link);
                        for child in TreeLinked::children(dom) {
                            self.walk(&child, body, &element_lang, link);
                        }
                        return;
                    }
                    _ => {}
                }
                let is_entry = matches!(role, "P" | "Div") && note_type.is_none() && self.citations.is_entry(element);
                let node = if is_entry { self.add_node(node, "BibEntry", true) } else { node };
                let link = if role == "Link" { Some(node) } else { link };
                let (node, link) = self.link_in(node, role, dom, element, &style, link);
                for child in TreeLinked::children(dom) {
                    self.walk(&child, node, &element_lang, link);
                }
            }
            ParsedData::Document(_) | ParsedData::DocumentFragment => {
                for child in TreeLinked::children(dom) {
                    self.walk(&child, parent, lang, link);
                }
            }
            _ => {}
        }
    }

    /// Where the children of an element with this `role` go, and the link that they are in: an `<a>`
    /// that has another role (`<a role="heading" href>`) still is a link, inside of its element.
    fn link_in(
        &mut self,
        node: StructNodeId,
        role: &str,
        dom: &DomRef,
        element: &ElementData,
        style: &ComputedValues,
        link: Option<StructNodeId>,
    ) -> (StructNodeId, Option<StructNodeId>) {
        if role == "Link" || !mapping_is_link(element, style) {
            return (node, link);
        }
        let inner = self.add_node(node, "Link", true);
        self.describe(inner, dom, element, style);
        if let Some(entity) = dom.layout_entity.get() {
            self.tree.links.insert(entity.0.id(), inner);
        }
        (inner, Some(inner))
    }

    /// The description of the annotations of a link: its `aria-label`, for a citation the entry of the
    /// bibliography (its own text is only a number, say), or its text.
    fn link_description(&self, dom: &DomRef, element: &ElementData) -> String {
        let given = |text: String| Some(collapse_whitespace(&text)).filter(|text| !text.is_empty());
        let entry = || {
            let entry = self.citations.target(element).filter(|_| has_role(element, &["doc-biblioref"]))?;
            let mut text = String::new();
            visible_text(entry, &mut text);
            given(text)
        };
        let own_text = || {
            let mut text = String::new();
            text_content(dom, &mut text);
            given(text)
        };
        attribute(element, "aria-label")
            .and_then(given)
            .or_else(entry)
            .or_else(own_text)
            .unwrap_or_else(|| attribute(element, "href").unwrap_or_default())
    }

    /// Adds the attributes and descriptions of the element to its node.
    fn describe(
        &mut self,
        node: StructNodeId,
        dom: &DomRef,
        element: &ElementData,
        style: &ComputedValues,
    ) {
        let link_text = (self.tree.nodes[node as usize].role == "Link").then(|| self.link_description(dom, element));
        let struct_node = &mut self.tree.nodes[node as usize];
        match struct_node.role {
            "L" => {
                struct_node.is_ordered = &*element.name.local == "ol";
                struct_node.attributes.push((
                    "List",
                    "ListNumbering",
                    AttributeValue::Name(Name::from(list_numbering(&style.appearance.list_style_type))),
                ));
            }
            "TH" | "TD" => {
                if struct_node.role == "TH" {
                    struct_node.attributes.push((
                        "Table",
                        "Scope",
                        AttributeValue::Name(Name::from(header_scope(dom, element))),
                    ));
                }
                for (name, key) in [("colspan", "ColSpan"), ("rowspan", "RowSpan")] {
                    let span = attribute(element, name)
                        .and_then(|span| span.trim().parse::<i64>().ok())
                        .filter(|&span| span > 1);
                    if let Some(span) = span {
                        struct_node
                            .attributes
                            .push(("Table", key, AttributeValue::Integer(span)));
                    }
                }
            }
            "Formula" => {
                struct_node.alt = Some(formula_alt(dom, element));
                struct_node.mathml = (element.name.ns == ns!(mathml)).then(|| mathml_source::serialize(dom)).flatten();
            }
            "Figure" => struct_node.alt = figure_alt(dom, element),
            "Link" => {
                struct_node.link_text = link_text;
                struct_node.is_backlink = has_role(element, &["doc-backlink"]);
            }
            "Span" if &*element.name.local == "abbr" => {
                struct_node.expansion = attribute(element, "title")
            }
            _ => {}
        }
        if let Some(label) = attribute(element, "aria-label").filter(|l| !l.trim().is_empty()) {
            if struct_node.alt.is_none() && matches!(struct_node.role, "Figure" | "Formula") {
                struct_node.alt = Some(label);
            }
        }
    }
}

fn find_root_lang(dom: &DomRef) -> Option<String> {
    TreeLinked::children(dom).find_map(|child| {
        let ParsedData::Element(element) = &child.html_data else {
            return None;
        };
        attribute(element, "lang")
            .or_else(|| {
                element
                    .attributes
                    .borrow()
                    .get(&QualName::new(None, ns!(xml), LocalName::from("lang")))
                    .map(|attribute| attribute.value.to_string())
            })
            .map(|lang| lang.trim().to_owned())
            .filter(|lang| is_language_tag(lang))
    })
}

/// Whether `tag` has the syntax of a language identifier (ISO 32000-1 14.9.2, RFC 3066), which
/// PDF/UA requires of every `Lang` (ISO 14289-1 7.2). A `lang` attribute that is not one (like
/// the `$lang$` of an unfilled template) gives no language.
pub(crate) fn is_language_tag(tag: &str) -> bool {
    let mut subtags = tag.split('-');
    let primary = subtags.next().unwrap_or("");
    (1..=8).contains(&primary.len())
        && primary.bytes().all(|b| b.is_ascii_alphabetic())
        && subtags.all(|subtag| {
            (1..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

impl StructureTree {
    /// Builds the structure tree of the DOM. The layout entities must have been assigned.
    pub fn build(dom: &DomRef) -> Self {
        Self::build_tree(dom, HashMap::new(), HashSet::new())
    }

    pub(crate) fn build_with_footnotes(dom: &DomRef, world: &World) -> Self {
        let calls = world.read_storage::<FootnoteCall>();
        let text = world.read_storage::<TextRun>();
        let footnote_calls = (&world.entities(), &calls)
            .join()
            .filter(|(_, call)| text.get(call.0).is_some_and(|run| run.text != FootnoteCall::SUPPRESSED_TEXT))
            .map(|(body, call)| (body, call.0))
            .collect();
        let images = (&world.entities(), &world.read_storage::<ImageBox>()).join().map(|(entity, _)| entity).collect();
        Self::build_tree(dom, footnote_calls, images)
    }

    fn build_tree(dom: &DomRef, footnote_calls: HashMap<Entity, Entity>, images: HashSet<Entity>) -> Self {
        let lang = find_root_lang(dom);
        let mut citations = Citations::default();
        citations.collect(dom);
        let mut builder = Builder {
            citations,
            tree: StructureTree {
                nodes: vec![StructNode::new("Document", None)],
                metadata: crate::metadata::from_dom(dom, lang.as_deref()),
                lang,
                ..Default::default()
            },
            implicit_paragraphs: HashMap::new(),
            footnote_calls,
            images,
            slot_nodes: vec![],
        };
        // the language that `Lang` entries are relative to is the one of the computed style of
        // the root element (normalised the same way)
        let root_lang = builder
            .tree
            .lang
            .as_deref()
            .map(crate::style::properties::computed::Language::from_tag)
            .and_then(|lang| lang.tag().map(str::to_owned))
            .unwrap_or_default();
        builder.walk(dom, 0, &root_lang, None);
        builder.tree
    }

    /// The tag for the content that `entity` paints, at the logical `offset` in it.
    pub fn content_tag(&self, entity: Entity, offset: usize) -> Option<ContentTag> {
        self.content
            .get(&entity.id())
            .map(|&(node, slot)| ContentTag {
                node,
                slot,
                offset: offset as u32,
            })
    }

    /// The `Link` node of a hyperlink that contains `entity`.
    pub fn link_node(&self, entity: Entity) -> Option<StructNodeId> {
        self.links.get(&entity.id()).copied()
    }

    /// Puts the links in the boxes that are copies of others into the `Link` nodes of the originals. `copies` are the
    /// copies, each with its original.
    pub fn copy_links(&mut self, copies: &[(Entity, Entity)]) {
        for (copy, original) in copies {
            if let Some(node) = self.link_node(*original) {
                self.links.insert(copy.id(), node);
            }
        }
    }

    /// The place of the element with the box `entity` in the structure.
    pub fn target(&self, entity: Entity) -> Option<StructTarget> {
        self.targets.get(&entity.id()).copied()
    }

    /// The place of `node`, or of the closest element around it that has one: the structure has
    /// nothing of the elements in `aria-hidden`, for example.
    pub fn target_of(&self, node: &DomRef) -> Option<StructTarget> {
        let mut element = Some(node.clone());
        while let Some(node) = element {
            if let Some(target) = node.layout_entity.get().and_then(|entity| self.target(entity.0)) {
                return Some(target);
            }
            element = node.parent();
        }
        (!self.nodes.is_empty()).then_some(StructTarget::DOCUMENT)
    }

    pub fn role(&self, node: StructNodeId) -> &'static str {
        self.nodes[node as usize].role
    }

    /// The tree as indented text (`role [lang] (n content slots)`), for tests and debugging.
    pub fn outline(&self) -> String {
        fn write(tree: &StructureTree, node: StructNodeId, depth: usize, out: &mut String) {
            let struct_node = &tree.nodes[node as usize];
            out.push_str(&"  ".repeat(depth));
            out.push_str(struct_node.role);
            if let Some(lang) = &struct_node.lang {
                out.push_str(&format!(" lang={}", lang));
            }
            for (_, key, value) in &struct_node.attributes {
                match value {
                    AttributeValue::Name(name) => out.push_str(&format!(" {}={}", key, name)),
                    AttributeValue::Integer(n) => out.push_str(&format!(" {}={}", key, n)),
                    other => out.push_str(&format!(" {}={:?}", key, other)),
                }
            }
            let content = struct_node
                .kids
                .iter()
                .filter(|kid| matches!(kid, Kid::Content(_)))
                .count();
            if content > 0 {
                out.push_str(&format!(" #{}", content));
            }
            out.push('\n');
            for kid in &struct_node.kids {
                if let Kid::Node(kid) = kid {
                    write(tree, *kid, depth + 1, out);
                }
            }
        }
        let mut out = String::new();
        if !self.nodes.is_empty() {
            write(self, 0, 0, &mut out);
        }
        out
    }
}

/// A marked-content sequence: `(offset, page, stream, mcid)`.
type MarkedContent = (u32, usize, usize, i64);

/// A content stream with marked content: the one of a page, or of a form that is painted on it (the
/// transparency group of an element with `opacity`).
#[derive(Debug)]
struct ContentStream {
    page: usize,
    /// The key in the parent tree.
    key: i64,
    form: Option<FormReference>,
    /// The structure node of every MCID.
    mcids: Vec<StructNodeId>,
}

/// An element of the structure tree as it is written. The elements begin with one for every
/// [`StructNode`], by its id; the ones after those are only there because of the rules of PDF 2.0.
#[derive(Debug, Default)]
struct WrittenElement {
    role: &'static str,
    parent: Option<StructNodeId>,
    /// The children that are written.
    kids: Vec<Kid>,
    /// Whether the element is in the file: a node without content is not.
    is_written: bool,
    reference: Option<IndirectReference<StructElem>>,
    /// The elements that this one refers to (`/Ref`, PDF 2.0).
    refers_to: Vec<StructNodeId>,
    /// The columns and rows of a table cell.
    spans: (usize, usize),
    /// Whether an item of the list has a label.
    has_labels: bool,
    footnote_call: Option<StructNodeId>,
    note_type: Option<&'static str>,
}

impl WrittenElement {
    /// Whether it is a note and nothing more specific (a list, say).
    fn is_note(&self) -> bool {
        self.note_type.is_some() && matches!(self.role, "Div" | "P" | "Span" | "Sect")
    }

    /// The attributes of the element for its `node`, as `(owner, key, value)`: the ones that go with
    /// the role that it is written with.
    fn attributes(&self, node: Option<&StructNode>) -> Vec<(&'static str, &'static str, AttributeValue)> {
        let name = |name: &'static str| AttributeValue::Name(Name::from(name));
        let mut attributes = vec![];
        for (owner, key, value) in node.map_or(&[][..], |node| &node.attributes) {
            let value = match (*owner, *key) {
                ("Table", _) if !matches!(self.role, "TH" | "TD") => continue,
                ("List", _) if self.role != "L" => continue,
                ("Layout", _) if self.role != "Span" => continue,
                (_, "ColSpan") => AttributeValue::Integer(self.spans.0 as i64),
                (_, "RowSpan") => AttributeValue::Integer(self.spans.1 as i64),
                (_, "ListNumbering") if self.has_labels && *value == name("None") => {
                    name(if node.is_some_and(|node| node.is_ordered) { "Ordered" } else { "Unordered" })
                }
                _ => value.clone(),
            };
            if value != AttributeValue::Integer(1) {
                attributes.push((*owner, *key, value));
            }
        }
        if self.role == "FENote" {
            attributes.push(("FENote", "NoteType", name(self.note_type.unwrap_or("None"))));
        }
        attributes
    }
}

/// A hyperlink of the document, as the structure needs it.
#[derive(Debug, Clone, Copy)]
pub struct RecordedLink {
    /// The `Link`.
    pub node: StructNodeId,
    /// The page that the annotation is on.
    pub page: usize,
    /// Where it leads to and the page of that, if this is in the document.
    pub target: Option<(StructTarget, usize)>,
}

/// Assigns MCIDs to the tagged content while the pages are written, and writes the structure
/// tree when all pages are done.
#[derive(Debug)]
pub struct TagRecorder<'t> {
    tree: &'t StructureTree,
    /// The content streams: the ones of the pages, by page, then the ones of the forms.
    streams: Vec<ContentStream>,
    /// The marked-content sequences of every content slot.
    slots: HashMap<u32, Vec<MarkedContent>>,
    /// Whether the file may have what PDF 2.0 adds to the structure.
    is_pdf2: bool,
    /// When the file is made, which is the date of its associated files.
    date: Option<lemon_pdf::metadata::Date>,
    /// The link annotations of every `Link` node: `(page, annotation, parent tree key)`.
    annotations: HashMap<StructNodeId, Vec<(usize, IndirectReference<Annotation>, i64)>>,
    /// The next free key in the parent tree.
    next_key: i64,
    /// The elements, by node ([`TagRecorder::assign_elements`]).
    elements: Vec<WrittenElement>,
    /// The page that the content of every node begins on, if it has any.
    first_pages: Vec<Option<usize>>,
}

impl<'t> TagRecorder<'t> {
    /// `is_pdf2`: whether the file may have what PDF 2.0 adds to the structure.
    pub fn new(tree: &'t StructureTree, num_pages: usize, is_pdf2: bool, date: Option<lemon_pdf::metadata::Date>) -> Self {
        TagRecorder {
            tree,
            streams: (0..num_pages)
                .map(|page| ContentStream { page, key: page as i64, form: None, mcids: vec![] })
                .collect(),
            slots: HashMap::new(),
            is_pdf2,
            date,
            annotations: HashMap::new(),
            // the keys `0..num_pages` are the pages
            next_key: num_pages as i64,
            elements: vec![],
            first_pages: vec![],
        }
    }

    /// Begins a form that is painted in the content stream `outer`: a page or another form. Returns
    /// the content stream of the form and its key in the parent tree. The form is given to
    /// [`end_form`](Self::end_form) when it is written.
    pub fn begin_form(&mut self, outer: usize) -> (usize, i64) {
        let key = self.new_key();
        self.streams.push(ContentStream { page: self.streams[outer].page, key, form: None, mcids: vec![] });
        (self.streams.len() - 1, key)
    }

    pub fn end_form(&mut self, stream: usize, form: FormReference) {
        self.streams[stream].form = Some(form);
    }

    fn new_key(&mut self) -> i64 {
        self.next_key += 1;
        self.next_key - 1
    }

    /// Assigns an MCID to tagged content in a content stream: a page, or a form from
    /// [`begin_form`](Self::begin_form). Returns the structure type to mark the
    /// content with and the MCID.
    pub fn mark(&mut self, stream: usize, tag: ContentTag) -> (&'static str, i64) {
        let ContentStream { page, ref mut mcids, .. } = self.streams[stream];
        let mcid = mcids.len() as i64;
        let mut node = tag.node;
        while !self.is_pdf2
            && let written = &self.tree.nodes[node as usize]
            && written.is_only_for_pdf2()
            && let Some(parent) = written.parent
        {
            node = parent;
        }
        mcids.push(node);
        self.slots
            .entry(tag.slot)
            .or_default()
            .push((tag.offset, page, stream, mcid));
        let role = match self.tree.role(node) {
            // (with a language)
            "Em" | "Strong" if !self.is_pdf2 => "Span",
            role => role,
        };
        (role, mcid)
    }

    /// The key in the parent tree for an annotation of the `Link` node `node`. The annotation
    /// is registered with [`TagRecorder::add_annotation`] once it is written.
    pub fn annotation_key(&mut self) -> i64 {
        self.new_key()
    }

    pub fn add_annotation(
        &mut self,
        node: StructNodeId,
        page: usize,
        annotation: IndirectReference<Annotation>,
        key: i64,
    ) {
        self.annotations
            .entry(node)
            .or_default()
            .push((page, annotation, key));
    }

    /// Decides which nodes are written, and gives them their references. Must be called when the
    /// content of all pages is marked, and before a [`destination`](Self::destination) is asked
    /// for. `links` are all links that will get annotations.
    pub fn assign_elements(
        &mut self,
        context: &mut DocumentContext,
        links: &[RecordedLink],
    ) {
        let tree = self.tree;
        let count = tree.nodes.len();
        let mut link_pages: HashMap<StructNodeId, usize> = HashMap::new();
        for link in links {
            link_pages.entry(link.node).or_insert(link.page);
        }

        // where the content of a node begins, in logical order; children have larger ids than
        // their parents
        let mut first_pages: Vec<Option<usize>> = vec![None; count];
        for id in (0..count).rev() {
            let kids = tree.nodes[id].kids.iter();
            let content = kids.filter_map(|kid| match *kid {
                Kid::Node(kid) => first_pages[kid as usize],
                Kid::Content(slot) => self.slots.get(&slot)?.iter().min().map(|&(_, page, ..)| page),
            });
            first_pages[id] = content.into_iter().next().or_else(|| link_pages.get(&(id as StructNodeId)).copied());
        }

        // a node is kept if it has content
        let mut keep: Vec<bool> = first_pages.iter().map(Option::is_some).collect();
        if let Some(document) = keep.first_mut() {
            *document = true;
        }
        for id in 0..count {
            if keep[id] || !is_table_part(tree.nodes[id].role) {
                continue;
            }
            // empty cells and rows of a table that has content keep the table regular (with
            // everything that they are in)
            let mut path = vec![id];
            while let Some(parent) = tree.nodes[path[path.len() - 1]].parent {
                let parent = parent as usize;
                if tree.nodes[parent].role == "Table" {
                    if first_pages[parent].is_some() {
                        path.iter().for_each(|&id| keep[id] = true);
                    }
                    break;
                }
                path.push(parent);
            }
        }
        self.first_pages = first_pages;

        self.elements = tree.nodes.iter().enumerate().map(|(id, node)| {
            let mut kids = node.kids.clone();
            kids.retain(|kid| match *kid {
                Kid::Node(kid) => keep[kid as usize],
                Kid::Content(slot) => self.slots.contains_key(&slot),
            });
            let span = |name: &str| {
                let value = node.attributes.iter().find(|(_, key, _)| *key == name).map(|(_, _, value)| value);
                match value {
                    Some(&AttributeValue::Integer(span)) => span.max(1) as usize,
                    _ => 1,
                }
            };
            WrittenElement {
                role: node.role,
                parent: node.parent,
                kids,
                is_written: keep[id],
                spans: (span("ColSpan"), span("RowSpan")),
                footnote_call: node.footnote_call,
                note_type: node.note_type,
                ..WrittenElement::default()
            }
        }).collect();
        if self.is_pdf2 && count > 0 {
            pdf2::normalize(&mut self.elements);
            self.add_references(links);
        } else {
            for element in &mut self.elements {
                if element.is_note() {
                    element.role = "Note";
                } else if matches!(element.role, "Em" | "Strong") {
                    element.role = "Span";
                }
            }
            // (from the innermost: the children have larger ids)
            for id in (0..count).rev().filter(|&id| tree.nodes[id].is_only_for_pdf2()) {
                let Some(parent) = self.elements[id].parent.filter(|_| self.elements[id].is_written) else { continue };
                let kids = std::mem::take(&mut self.elements[id].kids);
                self.elements[id].is_written = false;
                for kid in &kids {
                    if let Kid::Node(kid) = *kid {
                        self.elements[kid as usize].parent = Some(parent);
                    }
                }
                let siblings = &mut self.elements[parent as usize].kids;
                let place = siblings.iter().position(|kid| matches!(*kid, Kid::Node(kid) if kid as usize == id));
                let place = place.expect("an element is a child of its parent");
                siblings.splice(place..=place, kids);
            }
        }
        for element in &mut self.elements {
            element.reference = element.is_written.then(|| context.create_reference());
        }
    }

    /// Adds the references between elements: from the entries of a table of contents and the links in
    /// the text to what they lead to, and between footnotes and their calls.
    fn add_references(&mut self, links: &[RecordedLink]) {
        let mut references: Vec<(StructNodeId, StructNodeId)> = vec![];
        for link in links {
            let Some((target, page)) = link.target else { continue };
            let mut around = Some(link.node);
            while let Some(id) = around.filter(|&id| self.elements[id as usize].role != "TOCI") {
                around = self.elements[id as usize].parent;
            }
            let from = match (around, self.elements[link.node as usize].parent) {
                (Some(entry), _) => entry,
                (None, _) if self.tree.nodes[link.node as usize].is_backlink => continue,
                (None, Some(parent)) if self.tree.nodes.get(parent as usize).is_some_and(|node| node.role == "Reference") => parent,
                (None, _) => link.node,
            };
            // (in the text, a link to the document as a whole refers to nothing in it)
            let Some(target) = self.target_node(target, page).filter(|&target| around.is_some() || target != 0) else { continue };
            references.push((from, target));
            if self.elements[target as usize].role == "FENote" {
                // a note refers to everything that refers to it
                references.push((target, from));
            }
        }
        for (id, element) in self.elements.iter().enumerate() {
            if let Some(call) = element.footnote_call.filter(|&call| element.role == "FENote" && self.elements[call as usize].is_written) {
                references.extend([(call, id as StructNodeId), (id as StructNodeId, call)]);
            }
        }
        for (from, to) in references {
            let refers_to = &mut self.elements[from as usize].refers_to;
            if !refers_to.contains(&to) {
                refers_to.push(to);
            }
        }
    }

    /// The structure element that a destination on `page` leads to, and whether its content begins
    /// on that page: a position on the page only means something for the element if it does.
    ///
    /// This is the node of the target if it has content. Otherwise it is the content after it, if
    /// that is on the page and in the same parent, or the closest element around it.
    pub fn destination(&self, target: StructTarget, page: usize) -> Option<(IndirectReference<StructElem>, bool)> {
        let node = self.target_node(target, page)? as usize;
        Some((self.elements[node].reference?, self.first_pages[node] == Some(page)))
    }

    fn target_node(&self, target: StructTarget, page: usize) -> Option<StructNodeId> {
        let has_content = |node: usize| self.first_pages.get(node).is_some_and(Option::is_some);
        let (node, parent) = (target.node as usize, target.parent as usize);
        // (the next node of a target between blocks can be outside of the parent)
        if has_content(node) && (node == parent || self.is_in(node, parent)) {
            return Some(target.node);
        }
        let next = (node + 1..self.first_pages.len()).find(|&next| has_content(next));
        if let Some(next) = next
            && self.first_pages[next] == Some(page)
            && self.is_in(next, parent)
        {
            return Some(next as StructNodeId);
        }
        let mut around = Some(target.parent);
        while let Some(node) = around {
            if has_content(node as usize) {
                return Some(node);
            }
            around = self.tree.nodes[node as usize].parent;
        }
        (!self.elements.is_empty()).then_some(0)
    }

    /// Whether an image that is written has no text alternative.
    pub fn has_image_without_alt(&self) -> bool {
        self.elements.iter().enumerate().any(|(id, element)| {
            let alt = self.tree.nodes.get(id).and_then(|node| node.alt.as_deref());
            element.is_written && element.role == "Figure" && alt.is_none_or(|alt| alt.trim().is_empty())
        })
    }

    /// What keeps the file from conforming to PDF/UA-2 in the structure of the document. It is for
    /// the author to put right: nothing here can know what an image shows.
    pub fn pdfua2_violations(&self, links: &[RecordedLink]) -> Vec<&'static str> {
        let written = |role: &'static str| {
            self.elements.iter().enumerate().filter(move |(_, element)| element.is_written && element.role == role)
        };
        let mut violations = vec![];
        if self.tree.lang.is_none() {
            violations.push("a document without a language (`lang` on the root element)");
        }
        if self.tree.metadata.title.is_empty() {
            violations.push("a document without a `<title>`");
        }
        if self.has_image_without_alt() {
            violations.push("an image without a text alternative (`alt`, which is empty for a decoration)");
        }
        if written("TOCI").any(|(_, entry)| entry.refers_to.is_empty()) {
            violations.push("an entry of a table of contents that does not link to a place in the document");
        }
        // (a row of a table that is a link, say)
        let is_link = |role: &str| matches!(role, "Link" | "Reference");
        if links.iter().any(|link| !is_link(self.elements[link.node as usize].role)) {
            violations.push("a link at a place where the structure cannot have one");
        }
        if self.tree.has_private_use || self.tree.nodes.iter().any(|node| {
            node.alt.iter().chain(&node.link_text).any(|text| text.contains(is_private_use))
        }) {
            violations.push("characters of the private use area of Unicode (use an image, or `aria-hidden` for a decoration)");
        }
        violations
    }

    /// Whether `node` is in `ancestor`.
    fn is_in(&self, node: usize, ancestor: usize) -> bool {
        let mut parent = self.tree.nodes[node].parent;
        while let Some(node) = parent {
            if node as usize == ancestor {
                return true;
            }
            parent = self.tree.nodes[node as usize].parent;
        }
        false
    }

    /// Writes the MathML of the formulas that are written, as associated files, if the file can have
    /// them: PDF 2.0 (a PDF/A-3 file could as well, but is written as it was before there was PDF
    /// 2.0). Equal formulas share a file. They are not in the list of attachments of the document.
    fn write_mathml(
        &self,
        context: &mut DocumentContext,
    ) -> std::io::Result<HashMap<StructNodeId, AssociatedFileRef>> {
        let mut associated = HashMap::new();
        if context.pdfa().is_some() || !context.allows(Feature::AssociatedFiles) {
            return Ok(associated);
        }
        let mut files: HashMap<&str, AssociatedFileRef> = HashMap::new();
        for (id, node) in self.tree.nodes.iter().enumerate() {
            let Some(mathml) = node.mathml.as_deref().filter(|_| self.elements[id].is_written && self.elements[id].role == "Formula") else {
                continue;
            };
            let file = match files.get(mathml) {
                Some(&file) => file,
                None => {
                    let mut options = AssociatedFileOptions::new(
                        format!("formula-{:03}.mml", files.len() + 1),
                        "application/mathml+xml",
                        AfRelationship::Supplement,
                    )
                    .with_description("MathML of the formula");
                    options.mod_date = self.date.as_ref().map(|date| ByteString(date.to_pdf_date().into_bytes()));
                    let file = context.write_associated_file(mathml.as_bytes(), options)?;
                    files.insert(mathml, file);
                    file
                }
            };
            associated.insert(id as StructNodeId, file);
        }
        Ok(associated)
    }

    /// Writes the structure tree and registers it in the document catalog. The elements are the ones
    /// of [`assign_elements`](Self::assign_elements).
    pub fn finish(
        self,
        context: &mut DocumentContext,
        pages: &[IndirectReference<Page>],
    ) -> std::io::Result<()> {
        let tree = self.tree;
        if tree.nodes.is_empty() {
            return Ok(());
        }
        debug_assert!(self.elements.len() >= tree.nodes.len(), "`assign_elements` comes first");
        let namespace = match context.allows(Feature::StructureNamespaces) {
            true => Some(context.write_namespace(Namespace::pdf20())?),
            false => None,
        };

        let mathml = self.write_mathml(context)?;
        let root: IndirectReference<StructTreeRoot> = context.create_reference();
        let reference_of = |id: StructNodeId| self.elements[id as usize].reference;
        let mut ids = StructureIdTree::default();

        for (id, element) in self.elements.iter().enumerate() {
            let Some(reference) = element.reference else {
                continue;
            };
            let parent = match element.parent {
                Some(parent) => StructParent::Elem(reference_of(parent).expect("the parent of a kept node is kept")),
                None => StructParent::Root(root),
            };
            let mut elem = StructElem::new(struct_type(element.role), parent);
            if needs_pdf2_namespace(element.role) {
                elem.ns = namespace;
            }
            if element.role == "Note" {
                // PDF/UA-1 (7.9) wants a unique identifier, which the `id` of the HTML may not be
                let id = format!("note-{}", ids.names.len() + 1).into_bytes();
                ids.names.insert(id.clone(), reference);
                elem.id = Some(ByteString(id));
            }
            elem.references = element.refers_to.iter().filter_map(|&to| reference_of(to)).collect();

            // the page of the first marked content is the page of the element
            for &kid in &element.kids {
                match kid {
                    Kid::Node(kid) => {
                        elem.k.push(StructKid::Elem(reference_of(kid).expect("the children are written")))
                    }
                    Kid::Content(slot) => {
                        let mut sequences = self.slots[&slot].clone();
                        sequences.sort();
                        for (_, page, stream, mcid) in sequences {
                            let page_reference = pages[page];
                            let form = self.streams[stream].form;
                            if elem.pg.is_none() {
                                elem.pg = Some(page_reference);
                            }
                            elem.k.push(if elem.pg == Some(page_reference) && form.is_none() {
                                StructKid::Mcid(mcid)
                            } else {
                                StructKid::MarkedContent(MarkedContentReference {
                                    pg: Some(page_reference),
                                    stm: form,
                                    mcid,
                                })
                            });
                        }
                    }
                }
            }
            if let Some(annotations) = self.annotations.get(&(id as StructNodeId)) {
                for &(page, annotation, _) in annotations {
                    elem.k.push(StructKid::Object(ObjectReference {
                        pg: Some(pages[page]),
                        obj: annotation,
                    }));
                }
            }

            let mut owners: Vec<AttributeObject> = vec![];
            let node = tree.nodes.get(id);
            for (owner, key, value) in element.attributes(node) {
                if key == "TextPosition" && namespace.is_none() {
                    continue;
                }
                let object = match owners.iter().position(|object| matches!(&object.owner, AttributeOwner::Standard(name) if name.as_str() == owner)) {
                    Some(index) => &mut owners[index],
                    None => {
                        owners.push(AttributeObject::new(owner));
                        owners.last_mut().unwrap()
                    }
                };
                object.attributes.insert(key.to_string(), value);
            }
            elem.a = owners;
            if let Some(node) = node {
                elem.lang = node.lang.clone().map(TextString);
                elem.alt = node.alt.clone().map(TextString);
                elem.e = node.expansion.clone().map(TextString);
            }
            elem.af.extend(mathml.get(&(id as StructNodeId)));
            context.write_reserved_object(reference, elem)?;
        }

        // the parent tree: the pages and forms, then the annotations
        let mut parent_tree = NumberTree::default();
        for stream in &self.streams {
            let elements = stream
                .mcids
                .iter()
                .map(|&node| reference_of(node))
                .collect();
            parent_tree
                .nums
                .insert(stream.key, ParentTreeEntry::Page(elements));
        }
        let mut annotation_entries: Vec<(i64, StructNodeId)> = self
            .annotations
            .iter()
            .flat_map(|(&node, annotations)| annotations.iter().map(move |a| (a.2, node)))
            .collect();
        annotation_entries.sort();
        for (key, node) in annotation_entries {
            if let Some(reference) = reference_of(node) {
                parent_tree
                    .nums
                    .insert(key, ParentTreeEntry::Object(reference));
            }
        }

        let document = reference_of(0).expect("the document is written");
        let mut tree_root = StructTreeRoot::new(vec![document], parent_tree, self.next_key);
        tree_root.namespaces = namespace.into_iter().collect();
        tree_root.id_tree = (!ids.names.is_empty()).then_some(ids);
        context.write_reserved_object(root, tree_root)?;
        context.set_struct_tree_root(root);
        // without `/MarkInfo << /Marked true >>` the document is not a tagged PDF (ISO 32000-1
        // 14.8), and readers that check the flag ignore the structure tree
        context.set_marked(true);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout;
    use crate::style::device::Device;
    use crate::style::properties::computed::PixelLength;

    fn structure(html: &str) -> StructureTree {
        let dom = crate::parser::generate_render_tree(html);
        let device = Device {
            width: PixelLength(793.7),
            height: PixelLength(1123.0),
        };
        let world = layout::layout(
            dom,
            device,
            false,
            std::path::Path::new("."),
        )
        .unwrap();
        (*specs::WorldExt::read_resource::<StructureTree>(&world)).clone()
    }

    #[test]
    fn a_table_of_contents_is_a_toc_of_items_with_references() {
        // ISO 32000-1, 14.8.4.3: `TOC` holds `TOCI` and, for the sub-entries of an item, a `TOC`
        // after it; the link of an item is a `Reference` that holds the `Link`
        let tree = structure(
            "<style>ol { list-style: none }</style>\
             <nav role=\"doc-toc\"><ol><li><a href=\"#a\">A</a><ol><li><a href=\"#b\">B</a></li></ol></li>\
             <li><a href=\"#c\">C</a></li></ol></nav>\
             <h1 id=a>A</h1><h1 id=b>B</h1><h1 id=c>C</h1>",
        );
        assert_eq!(
            tree.outline(),
            "Document\n  TOC\n    TOCI\n      Reference\n        Link #1\n    TOC\n      TOCI\n        Reference\n          Link #1\n    TOCI\n      Reference\n        Link #1\n  H1 #1\n  H1 #1\n  H1 #1\n"
        );
    }

    #[test]
    fn the_entries_of_a_table_of_contents_that_is_not_a_list_are_items() {
        let tree = structure(
            "<style>a, p { display: block }</style><div role=\"doc-toc\"><h2>Contents</h2>\
             <a href=\"#a\">A <span>one</span></a><p>Plain entry</p></div><h1 id=a>A</h1>",
        );
        assert_eq!(
            tree.outline(),
            "Document\n  TOC\n    H2 #1\n    TOCI\n      Reference\n        Link #2\n    TOCI #1\n  H1 #1\n"
        );
    }

    #[test]
    fn a_list_that_is_not_a_table_of_contents_stays_a_list() {
        let tree = structure("<nav><ol><li><a href=\"#a\">A</a></li></ol></nav><h1 id=a>A</h1>");
        assert_eq!(
            tree.outline(),
            "Document\n  Sect\n    L ListNumbering=Decimal\n      LI\n        Lbl #1\n        LBody\n          Reference\n            Link #1\n  H1 #1\n"
        );
    }

    #[test]
    fn the_number_of_an_item_of_a_table_of_contents_is_its_label() {
        let tree = structure("<nav role=\"doc-toc\"><ol><li><a href=\"#a\">A</a></li></ol></nav><h1 id=a>A</h1>");
        assert_eq!(tree.outline(), "Document\n  TOC\n    TOCI\n      Lbl #1\n      Reference\n        Link #1\n  H1 #1\n");
    }

    #[test]
    fn the_link_of_an_item_keeps_its_text_for_the_annotation() {
        let tree = structure("<nav role=\"doc-toc\"><ol><li><a href=\"#a\">Chapter  one</a></li></ol></nav><h1 id=a>A</h1>");
        let link = tree.nodes.iter().find(|node| node.role == "Link").unwrap();
        assert_eq!(link.link_text.as_deref(), Some("Chapter one"));
    }

    #[test]
    fn headings_and_paragraphs() {
        let tree = structure("<h1>Title</h1><p>Some <em>emphasised</em> text.</p>");
        assert_eq!(tree.outline(), "Document\n  H1 #1\n  P #2\n    Em #1\n");
    }

    #[test]
    fn text_in_divisions_gets_an_implicit_paragraph() {
        let tree = structure("<div>loose <b>text</b><p>para</p>more</div>");
        assert_eq!(tree.outline(), "Document\n  Div\n    P #2\n    P #1\n    P #1\n");
    }

    #[test]
    fn lists_have_labels_and_bodies() {
        let tree = structure("<ol><li>one</li><li>two</li></ol>");
        assert_eq!(
            tree.outline(),
            "Document\n  L ListNumbering=Decimal\n    LI\n      Lbl #1\n      LBody #1\n    LI\n      Lbl #1\n      LBody #1\n"
        );
    }

    #[test]
    fn table_headers_get_a_scope() {
        let tree = structure(
            "<table><tr><th>a</th><th>b</th></tr><tr><th>row</th><td colspan=2>c</td></tr></table>",
        );
        assert_eq!(
            tree.outline(),
            "Document\n  Table\n    TBody\n      TR\n        TH Scope=Column #1\n        TH Scope=Column #1\n      TR\n        TH Scope=Row #1\n        TD ColSpan=2 #1\n"
        );
    }

    #[test]
    fn embedded_images_are_figures_with_an_alternative() {
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let alts = |html: &str| {
            let tree = structure(html);
            tree.nodes.iter().filter(|node| node.role == "Figure").map(|node| node.alt.clone()).collect::<Vec<_>>()
        };
        let some = |text: &str| vec![Some(text.to_owned())];
        assert_eq!(alts(&format!("<object data='{png}' title=t><p>A  red</p> dot</object>")), some("A red dot"));
        assert_eq!(alts(&format!("<embed src='{png}' title=dot>")), some("dot"));
        assert_eq!(alts(&format!("<video poster='{png}' aria-label=clip title=t>no video</video>")), some("clip"));
        // without an image there is no figure
        assert!(alts("<object data='data:text/plain,x' type=text/plain>text</object>").is_empty());
    }

    #[test]
    fn language_changes_are_recorded() {
        let tree = structure(
            "<html lang=en><p>English <span lang=de>Deutsch</span></p><p lang=fr>Français</p></html>",
        );
        assert_eq!(tree.lang.as_deref(), Some("en"));
        assert_eq!(
            tree.outline(),
            "Document\n  P #1\n    Span lang=de #1\n  P lang=fr #1\n"
        );
    }

    #[test]
    fn links_and_hidden_content() {
        let tree = structure(
            "<p>See <a href='https://example.com'>the <em>site</em></a><span aria-hidden=true>*</span></p>",
        );
        assert_eq!(tree.outline(), "Document\n  P #1\n    Link #1\n      Em #1\n");
        let link = tree.nodes.iter().find(|node| node.role == "Link").unwrap();
        assert_eq!(link.link_text.as_deref(), Some("the site"));
    }

    #[test]
    fn a_link_is_described_by_its_label_or_the_entry_that_it_cites() {
        let tree = structure(
            "<p><a href='#one' role=doc-biblioref>1</a> <a href='#one' role=doc-biblioref aria-label=' Shannon  1948 '>1</a>\
             <a href='#one'>first</a> <a href='#none' role=doc-biblioref>2</a> <a href='#one' aria-label=''>empty</a></p>\
             <div role=list><div id=one role=listitem><div>[1]</div><div>C. E. Shannon,\n<em>A Theory</em><b hidden>no</b><i aria-hidden=true>no</i>.</div></div></div>",
        );
        let texts: Vec<&str> = tree.nodes.iter().filter_map(|node| node.link_text.as_deref()).collect();
        assert_eq!(texts, ["[1] C. E. Shannon, A Theory.", "Shannon 1948", "first", "2", "empty"]);
    }

    #[test]
    fn title_and_skipped_elements() {
        let tree = structure(
            "<head><title> My  Doc </title><style>p {}</style></head><p>x</p><p style='display:none'>y</p>",
        );
        assert_eq!(tree.metadata.title.default_text(), Some("My Doc"));
        assert_eq!(tree.outline(), "Document\n  P #1\n");
    }

    #[test]
    fn language_tags_are_checked() {
        for tag in ["en", "de-CH", "zh-Hant", "sr-Latn-RS", "x-klingon"] {
            assert!(is_language_tag(tag), "{tag}");
        }
        for tag in ["", "$lang$", "en_US", "en-", "-en", "toolongprimary"] {
            assert!(!is_language_tag(tag), "{tag}");
        }
    }

    fn mathml(html: &str) -> String {
        let tree = structure(html);
        let mut formulas = tree.nodes.iter().filter_map(|node| node.mathml.clone());
        let mathml = formulas.next().expect("a formula");
        assert_eq!(formulas.next(), None);
        // it is well-formed XML, and all of it is MathML
        let xml = usvg::roxmltree::Document::parse(&mathml).unwrap_or_else(|error| panic!("{error}: {mathml}"));
        for node in xml.descendants().filter(|node| node.is_element()) {
            assert_eq!(node.tag_name().namespace(), Some("http://www.w3.org/1998/Math/MathML"));
        }
        mathml
            .strip_prefix("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"")
            .unwrap()
            .to_owned()
    }

    #[test]
    fn the_mathml_of_a_formula_keeps_its_structure() {
        assert_eq!(
            mathml(
                "<p>a <math display=block><mfrac> <msqrt><mi>π</mi></msqrt> <msup><mi>x</mi><mn>2</mn></msup> </mfrac>\
                 <mo>&InvisibleTimes;</mo><mo stretchy=false>&lt;</mo><mtext>a &amp; b</mtext><mspace width=1em></mspace></math>"
            ),
            " display=\"block\"><mfrac><msqrt><mi>π</mi></msqrt><msup><mi>x</mi><mn>2</mn></msup></mfrac>\
             <mo>\u{2062}</mo><mo stretchy=\"false\">&lt;</mo><mtext>a &amp; b</mtext><mspace width=\"1em\"/></math>"
        );
    }

    #[test]
    fn the_mathml_of_a_formula_has_its_mathml_annotations() {
        assert_eq!(
            mathml(
                "<math><semantics><mi>x</mi><annotation encoding=\"application/x-tex\">x &amp; y</annotation>\
                 <annotation-xml encoding=\"MathML-Content\"><ci>x</ci></annotation-xml>\
                 <annotation-xml encoding=\"text/html\"><b>x</b></annotation-xml>\
                 <annotation src=\"x.txt\"></annotation></semantics></math>"
            ),
            "><semantics><mi>x</mi><annotation encoding=\"application/x-tex\">x &amp; y</annotation>\
             <annotation-xml encoding=\"MathML-Content\"><ci>x</ci></annotation-xml></semantics></math>"
        );
    }

    #[test]
    fn the_mathml_of_a_formula_has_nothing_that_belongs_to_the_document() {
        assert_eq!(
            mathml(
                "<style>.gone { display: none } mi::before { content: 'no' }</style>\
                 <math class=a id=f onclick='go()' data-x=1 style='color: red' intent='f(\"$x\")'><!-- no -->\
                 <mrow href='java\nscript:go()'><mi class=gone>y</mi><mi arg=x q\"r=1>x</mi>stray</mrow>\
                 <mtext>if <b>bold</b><img alt=' &lt;cat>' src='data:,'><script>go()</script></mtext></math>"
            ),
            " id=\"f\" intent=\"f(&quot;$x&quot;)\"><mrow><mi arg=\"x\">x</mi></mrow><mtext>if bold &lt;cat&gt;</mtext></math>"
        );
    }
}
