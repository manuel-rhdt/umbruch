use super::parse::{self, CssIdent, CssNamespace, CssString};
use crate::parser::ParsedData;
use crate::tree::{DomRef, ElementRef, TreeLinked};

use formel::host::{MathElement, MathStructure};
use html5ever::{LocalName, Namespace, QualName, local_name, ns};
use selectors::{
    attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint, SELECTOR_WHITESPACE},
    bloom::{BLOOM_HASH_MASK, BloomFilter},
    context::SelectorCaches,
    matching::{ElementSelectorFlags, MatchingContext},
};
use precomputed_hash::PrecomputedHash;
use selectors::Element as _;
use std::{borrow::Cow, cell::RefCell};

/// What matching the selectors of a document keeps from one element to the next, so that the
/// position of an element among its siblings, and what its ancestors are, is not found out again for
/// every selector. It is fastest for the elements in document order, and right for any order.
///
/// The elements must not be moved, added or removed while it is used. (Generated content is not an
/// element for selectors, and can be added.)
#[derive(Default)]
pub struct MatchingState {
    /// The positions of the elements that `:nth-child()` and the like were tried on, and what
    /// `:has()` found.
    pub(super) caches: SelectorCaches,
    /// The names, IDs, classes and namespaces of `ancestors`. A selector that needs one that is not
    /// in it does not match (see [`selectors::parser::AncestorHashes`]).
    pub(super) filter: BloomFilter,
    /// The ancestors of the element that was matched last, the outermost first, with their hashes
    /// in `filter`.
    ancestors: Vec<(ElementRef, Vec<u32>)>,
    /// The outermost element of the tree. The caches know elements by their address: this keeps
    /// them alive.
    root: Option<ElementRef>,
}

impl std::fmt::Debug for MatchingState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MatchingState").field("ancestors", &self.ancestors.len()).finish_non_exhaustive()
    }
}

impl MatchingState {
    /// Prepares for matching the selectors on `element`: its ancestors are put into the filter.
    pub(super) fn enter(&mut self, element: &ElementRef) {
        // the ancestors that are not in the filter, up to the first one that is
        let mut missing = vec![];
        let mut next = element.parent_element();
        let known = loop {
            let Some(ancestor) = next else { break 0 };
            if let Some(index) = self.ancestors.iter().rposition(|(known, _)| known.as_node() == ancestor.as_node()) {
                break index + 1;
            }
            next = ancestor.parent_element();
            missing.push(ancestor);
        };
        for (_, hashes) in self.ancestors.drain(known..) {
            hashes.into_iter().for_each(|hash| self.filter.remove_hash(hash));
        }
        for ancestor in missing.into_iter().rev() {
            let hashes = ancestor_hashes(&ancestor);
            hashes.iter().for_each(|&hash| self.filter.insert_hash(hash));
            self.ancestors.push((ancestor, hashes));
        }

        let root = self.ancestors.first().map_or(element, |(root, _)| root);
        if self.root.as_ref().is_none_or(|known| known.as_node() != root.as_node()) {
            self.caches = SelectorCaches::default();
            self.root = Some(root.clone());
        }
    }
}

/// The hashes of all that [`selectors::parser::AncestorHashes`] can ask of an element.
fn ancestor_hashes(element: &ElementRef) -> Vec<u32> {
    let mut hashes = vec![element.name.local.precomputed_hash(), element.name.ns.precomputed_hash()];
    let attributes = element.attributes.borrow();
    if let Some(id) = attributes.get(&QualName::new(None, ns!(), local_name!("id"))) {
        hashes.push(CssIdent::from(&*id.value).precomputed_hash());
    }
    if let Some(classes) = attributes.get(&QualName::new(None, ns!(), local_name!("class"))) {
        let classes = classes.value.split(SELECTOR_WHITESPACE).filter(|class| !class.is_empty());
        hashes.extend(classes.map(|class| CssIdent::from(class).precomputed_hash()));
    }
    hashes.iter_mut().for_each(|hash| *hash &= BLOOM_HASH_MASK);
    hashes
}

/// A pre-cascade view of an under/over element. The indices are copyable handles
/// to the DOM elements Formel visits while finding the scripts' core operators.
struct MathMarkup(RefCell<Vec<ElementRef>>);

impl MathStructure for MathMarkup {
    type NodeId = usize;

    fn element(&self, node: usize) -> Option<MathElement> {
        let nodes = self.0.borrow();
        let name = &nodes[node].name;
        (name.ns == ns!(mathml)).then(|| MathElement::from_local_name(&name.local))
    }

    fn children(&self, node: usize) -> impl Iterator<Item = usize> {
        let node = self.0.borrow()[node].as_node().clone();
        node.children()
            .filter_map(DomRef::into_element_ref)
            .filter(|child| child.pseudo_element().is_none())
            .map(|child| {
                let mut nodes = self.0.borrow_mut();
                let id = nodes.len();
                nodes.push(child);
                id
            })
    }

    fn attribute(&self, node: usize, name: &str) -> Option<Cow<'_, str>> {
        let name = QualName::new(None, ns!(), LocalName::from(name));
        self.0.borrow()[node].attributes.borrow().get(&name)
            .map(|attribute| Cow::Owned(attribute.value.to_string()))
    }

    fn text(&self, node: usize) -> Option<Cow<'_, str>> {
        let mut text = String::new();
        for child in self.0.borrow()[node].as_node().children() {
            if let ParsedData::Text(value) = &child.html_data {
                text.push_str(&value.borrow());
            }
        }
        Some(Cow::Owned(text))
    }
}

impl ElementRef {
    /// Called in preorder so the UA selectors on each script can read its parent's flags.
    pub(crate) fn resolve_math_accents(&self) {
        if self.name.ns == ns!(mathml)
            && matches!(&*self.name.local, "munder" | "mover" | "munderover")
        {
            let markup = MathMarkup(RefCell::new(vec![self.clone()]));
            self.as_node().math_accents.set(formel::host::accents(&markup, 0));
        }
    }
}

impl ElementRef {
    /// The language of the element for `:lang()`: the `xml:lang` or `lang` attribute of the
    /// closest ancestor-or-self that has one (`xml:lang` wins), empty if there is none.
    fn language(&self) -> String {
        let mut current = Some(self.clone());
        while let Some(element) = current {
            {
                let attributes = element.attributes.borrow();
                if let Some(attribute) = attributes
                    .get(&QualName::new(None, ns!(xml), local_name!("lang")))
                    .or_else(|| attributes.get(&QualName::new(None, ns!(), local_name!("lang"))))
                {
                    return attribute.value.to_string();
                }
            }
            current = element.parent_element();
        }
        String::new()
    }

    /// The directionality of the element for `:dir()` (HTML: the `dir` attribute of the element
    /// or of the closest ancestor that has a valid one, `auto` taken from the first strong
    /// character of the text, else left to right). It is not the CSS `direction`.
    fn text_direction(&self) -> parse::TextDirection {
        use parse::TextDirection::{Ltr, Rtl};
        let mut current = Some(self.clone());
        while let Some(element) = current {
            if element.name.ns == ns!(html) {
                let value = element
                    .attributes
                    .borrow()
                    .get(&QualName::new(None, ns!(), local_name!("dir")))
                    .map(|attribute| attribute.value.to_ascii_lowercase());
                match value.as_deref() {
                    Some("ltr") => return Ltr,
                    Some("rtl") => return Rtl,
                    Some("auto") => return first_strong_direction(element.as_node()).unwrap_or(Ltr),
                    _ => {}
                }
            }
            current = element.parent_element();
        }
        Ltr
    }
}

/// The direction of the first strong character in the text of `node`, skipping what has a
/// direction of its own (an element with a valid `dir`, `<bdi>`, `<script>`, `<style>`).
fn first_strong_direction(node: &DomRef) -> Option<parse::TextDirection> {
    use unicode_bidi::BidiClass::*;
    for child in node.children() {
        match &child.html_data {
            ParsedData::Text(text) => {
                for character in text.borrow().chars() {
                    match unicode_bidi::bidi_class(character) {
                        L => return Some(parse::TextDirection::Ltr),
                        R | AL => return Some(parse::TextDirection::Rtl),
                        _ => {}
                    }
                }
            }
            ParsedData::Element(element) if element.pseudo_element().is_none() => {
                let skip = matches!(&*element.name.local, "script" | "style" | "bdi" | "textarea")
                    || element
                        .attributes
                        .borrow()
                        .get(&QualName::new(None, ns!(), local_name!("dir")))
                        .is_some_and(|attribute| {
                            ["ltr", "rtl", "auto"].iter().any(|v| attribute.value.eq_ignore_ascii_case(v))
                        });
                if !skip {
                    if let Some(direction) = first_strong_direction(&child) {
                        return Some(direction);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Extended filtering of RFC 4647, 3.3.2 (as Selectors 4 asks for `:lang()`): whether the
/// language range matches the language tag, ignoring the case.
fn language_matches(range: &str, language: &str) -> bool {
    if range.is_empty() {
        return language.is_empty();
    }
    if language.is_empty() {
        return false;
    }
    let range: Vec<&str> = range.split('-').collect();
    let language: Vec<&str> = language.split('-').collect();
    if range[0] != "*" && !range[0].eq_ignore_ascii_case(language[0]) {
        return false;
    }
    let (mut r, mut l) = (1, 1);
    while r < range.len() {
        if range[r] == "*" {
            r += 1;
        } else if l >= language.len() {
            return false;
        } else if range[r].eq_ignore_ascii_case(language[l]) {
            r += 1;
            l += 1;
        } else if language[l].len() == 1 {
            // a singleton ends the part of the tag that can be skipped
            return false;
        } else {
            l += 1;
        }
    }
    true
}

impl selectors::Element for ElementRef {
    type Impl = parse::Selectors;

    #[inline]
    fn opaque(&self) -> selectors::OpaqueElement {
        let node: &crate::tree::NodeData = &self.as_node();
        selectors::OpaqueElement::new(node)
    }

    #[inline]
    fn is_html_slot_element(&self) -> bool {
        false
    }
    #[inline]
    fn parent_node_is_shadow_root(&self) -> bool {
        false
    }
    #[inline]
    fn containing_shadow_host(&self) -> Option<Self> {
        None
    }

    #[inline]
    fn parent_element(&self) -> Option<Self> {
        self.as_node().parent().and_then(DomRef::into_element_ref)
    }
    #[inline]
    fn prev_sibling_element(&self) -> Option<Self> {
        self.as_node()
            .preceding_siblings()
            // the iterator starts with the node itself
            .skip(1)
            .filter_map(DomRef::into_element_ref)
            .find(|element| element.pseudo_element().is_none())
    }
    #[inline]
    fn next_sibling_element(&self) -> Option<Self> {
        self.as_node()
            .following_siblings()
            // the iterator starts with the node itself
            .skip(1)
            .filter_map(DomRef::into_element_ref)
            .find(|element| element.pseudo_element().is_none())
    }
    #[inline]
    fn is_empty(&self) -> bool {
        self.as_node()
            .children()
            .all(|child| match child.html_data {
                // the generated content is not content of the document
                crate::parser::ParsedData::Element(ref element) => element.pseudo_element().is_some(),
                crate::parser::ParsedData::Text(ref text) => text.borrow().is_empty(),
                _ => true,
            })
    }
    #[inline]
    fn is_root(&self) -> bool {
        match self.as_node().parent() {
            None => false,
            Some(parent) => {
                if let crate::parser::ParsedData::Document(_) = parent.html_data {
                    true
                } else {
                    false
                }
            }
        }
    }

    #[inline]
    fn is_html_element_in_html_document(&self) -> bool {
        // FIXME: Have a notion of HTML document v.s. XML document?
        self.name.ns == ns!(html)
    }

    #[inline]
    fn is_link(&self) -> bool {
        self.name.ns == ns!(html)
            && (self.name.local == local_name!("a")
                || self.name.local == local_name!("area")
                || self.name.local == local_name!("link"))
            && self.attributes.borrow().contains_key(&QualName::new(
                None,
                ns!(),
                local_name!("href"),
            ))
    }

    #[inline]
    fn has_id(&self, id: &CssIdent, case_sensitivity: CaseSensitivity) -> bool {
        self.attributes
            .borrow()
            .get(&QualName::new(None, ns!(), local_name!("id")))
            .map_or(false, |id_attr| {
                case_sensitivity.eq(id.0.as_bytes(), id_attr.value.as_bytes())
            })
    }

    #[inline]
    fn has_class(&self, name: &CssIdent, case_sensitivity: CaseSensitivity) -> bool {
        let name = name.0.as_bytes();
        !name.is_empty()
            && match self
                .attributes
                .borrow()
                .get(&QualName::new(None, ns!(), local_name!("class")))
            {
                Some(class_attr) => class_attr
                    .value
                    .split(SELECTOR_WHITESPACE)
                    .any(|class| case_sensitivity.eq(class.as_bytes(), name)),
                _ => false,
            }
    }

    #[inline]
    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&CssNamespace>,
        local_name: &CssIdent,
        operation: &AttrSelectorOperation<&CssString>,
    ) -> bool {
        let attrs = self.attributes.borrow();
        match *ns {
            NamespaceConstraint::Any => attrs
                .iter()
                .any(|(name, attr)| name.local == local_name.0 && operation.eval_str(&attr.value)),
            NamespaceConstraint::Specific(ns_url) => attrs
                .get(&QualName::new(None, ns_url.0.clone(), local_name.0.clone()))
                .map_or(false, |attr| operation.eval_str(&attr.value)),
        }
    }

    fn match_pseudo_element(
        &self,
        pseudo: &parse::PseudoElement,
        context: &mut MatchingContext<parse::Selectors>,
    ) -> bool {
        // An element is never a pseudo-element. The last pseudo-element of a selector is skipped
        // when the pseudo-elements of an element are matched
        // (`MatchingMode::ForStatelessPseudoElement`); the one before it, the `::before` of
        // `::before::marker`, is reached here, and the caller has chosen the selectors that have
        // the right ones.
        matches!(pseudo, parse::PseudoElement::Before | parse::PseudoElement::After)
            && context.matching_mode() == selectors::matching::MatchingMode::ForStatelessPseudoElement
    }

    fn match_non_ts_pseudo_class(
        &self,
        pseudo: &parse::PseudoClass,
        _context: &mut MatchingContext<parse::Selectors>,
    ) -> bool {
        use parse::PseudoClass::*;
        match *pseudo {
            MathAccent => self.as_node().math_accents.get().over,
            MathAccentUnder => self.as_node().math_accents.get().under,
            Lang(ref ranges) => {
                let language = self.language();
                ranges.iter().any(|range| language_matches(range, &language))
            }
            Dir(direction) => self.text_direction() == direction,
            Active | Focus | Hover | Enabled | Disabled | Checked | Indeterminate | Visited => {
                false
            }
            AnyLink | Link => {
                self.name.ns == ns!(html)
                    && (self.name.local == local_name!("a")
                        || self.name.local == local_name!("area")
                        || self.name.local == local_name!("link"))
                    && self.attributes.borrow().contains_key(&QualName::new(
                        None,
                        ns!(),
                        local_name!("href"),
                    ))
            }
        }
    }
    fn is_pseudo_element(&self) -> bool {
        false
    }
    /// The pseudo-elements of an element are matched with the element itself in their place,
    /// so a nested pseudo-element (`::before::marker`) steps out of it to the same element.
    fn pseudo_element_originating_element(&self) -> Option<Self> {
        Some(self.clone())
    }
    fn has_local_name(&self, local_name: &LocalName) -> bool {
        &self.name.local == local_name
    }
    fn has_namespace(&self, ns: &Namespace) -> bool {
        &self.name.ns == ns
    }
    fn is_same_type(&self, other: &Self) -> bool {
        self.name.ns == other.name.ns && self.name.local == other.name.local
    }
    fn first_element_child(&self) -> Option<Self> {
        self.as_node()
            .children()
            .filter_map(DomRef::into_element_ref)
            .find(|element| element.pseudo_element().is_none())
    }
    fn apply_selector_flags(&self, _flags: ElementSelectorFlags) {}
    fn has_custom_state(&self, _name: &CssIdent) -> bool {
        false
    }
    fn imported_part(&self, _name: &CssIdent) -> Option<CssIdent> {
        None
    }
    fn is_part(&self, _name: &CssIdent) -> bool {
        false
    }
    fn add_element_unique_hashes(&self, _filter: &mut BloomFilter) -> bool {
        false
    }
}
