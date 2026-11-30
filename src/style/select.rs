use super::parse::{self, CssIdent, CssNamespace, CssString};
use crate::parser::ParsedData;
use crate::tree::{DomRef, ElementRef, TreeLinked};

use formel::host::{MathElement, MathStructure};
use html5ever::{LocalName, Namespace, QualName, local_name, ns};
use selectors::{
    attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint, SELECTOR_WHITESPACE},
    bloom::BloomFilter,
    matching::{ElementSelectorFlags, MatchingContext},
};
use std::{borrow::Cow, cell::RefCell};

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
