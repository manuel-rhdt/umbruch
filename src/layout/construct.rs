use super::components::{self, LayoutEntity, MathNode, MathSegment, Position, RootNode};
use super::inline::InlineFormattingContext;
use super::margin_boxes::{MarginBoxes, PageCounterOps, ResolvedMarginBox};
use super::pages::{self, PageContext};
use super::writing_mode::Flow;
use crate::ecs_hierarchy::{self, Child, HierarchyMut, Parent};
use super::{FontMap, text::Font};
use crate::parser::{ElementData, ParsedData};
use crate::style::parse::{MarginBoxKind, PropertyDeclarationBlock, PseudoElement, Styles};
use crate::style::properties::computed::{
    Clear, ComputedValues, Display, FontFamily, GenericSize, LengthPercentage, LineHeight,
    PixelLength as Px, PositionSpec, StyleBuilder, TabSize, TextAlign, color_to_paint,
};
use crate::style::properties::specified::{LineBreak, PropertyDeclaration, Text};
use crate::style::select::MatchingState;
use crate::traverse::{Traversal, Traverse};
use crate::tree::{DomRef, NodeData, TreeLinked};

use hashbrown::hash_map::EntryRef;
use html5ever::{Attribute, QualName, local_name, ns};
use specs::{Builder, Entities, Entity, SystemData, World, WorldExt, WriteStorage};

use super::text::fallback::{FontResolver, TextFonts, register_font};
use components::TextRun;
use std::collections::{HashMap, hash_map::RandomState};
use std::path::PathBuf;
use std::sync::Arc;

/// The content of a `foreignObject` element of an SVG image: laid out on its own, as a block of a
/// given size, because the SVG decides where it goes.
#[derive(Debug, Clone)]
pub struct IslandSpec {
    /// The `foreignObject` element, whose children are the content.
    pub node: DomRef,
    /// The size of the element in pixels, known when the SVG image is read.
    pub width: f32,
    pub height: f32,
}

/// What the `content` of a pseudo-element is made of.
enum ContentPiece {
    /// Text, and the references in it (`target-counter()` and the like).
    Text(String, Vec<super::references::ReferenceSpan>),
    Image(crate::style::properties::gradient::UrlImage),
    /// `leader()`: the string that is repeated.
    Leader(String),
}

/// The attribute of the inline element that a `leader()` of `content` makes: its value is the
/// string that fills the line.
const GENERATED_LEADER: &str = "data-umbruch-leader";

/// The string of the leader that the element makes, if it is one.
pub(super) fn leader_pattern(data: &ParsedData) -> Option<String> {
    let ParsedData::Element(element) = data else { return None };
    let attributes = element.attributes.borrow();
    let key = QualName::new(None, ns!(), html5ever::LocalName::from(GENERATED_LEADER));
    attributes.get(&key).map(|attribute| attribute.value.to_string())
}

/// The attribute that marks the `<img>` that the `content: url()` of a pseudo-element makes.
const GENERATED_IMAGE: &str = "data-umbruch-generated";

/// Whether the node is the image of a `content: url()`.
fn is_generated_image(node: &DomRef) -> bool {
    node.clone().into_element_ref().is_some_and(|element| {
        element.attributes.borrow().contains_key(&QualName::new(None, ns!(), html5ever::LocalName::from(GENERATED_IMAGE)))
    })
}

/// What the `content` of a `::marker` makes of the text of a marker.
#[derive(Debug, Clone)]
enum MarkerText {
    /// `normal`: the marker of the `list-style-type`.
    Default,
    /// `none`: no marker.
    Hidden,
    /// Text of `content`: the marker is this text and nothing else.
    Explicit(String),
}

/// The style and the text that the rules for the `::marker` of a list item give its marker.
#[derive(Debug, Clone)]
struct MarkerOverride {
    style: ComputedValues,
    text: MarkerText,
}

/// tracks state while traversing the html document and builds a flow tree.
#[derive(Debug)]
pub struct FlowConstructor {
    pub(crate) styles: Styles,
    stylesheet_base_dir: PathBuf,
    entity_constructor: EntityConstructor,
    /// The `<svg>` element whose contents are being traversed: they are not laid out.
    inside_replaced: Option<DomRef>,
    /// The outermost `<svg>` elements of the document, found when the first one is needed.
    svg_roots: Option<Vec<DomRef>>,
    /// The `foreignObject` elements of the SVG images, in the order of their handles.
    pub islands: Vec<IslandSpec>,
    /// The `foreignObject` element that is laid out as the root of the document, with its size.
    island_root: Option<(DomRef, f32, f32)>,
    /// The counters and quotation marks, which follow the traversal of the tree.
    counters: super::counters::CounterState,
    /// A note body has its own whitespace context. Save the main text state at its call.
    footnote_whitespace: Option<(DomRef, bool, bool)>,
    /// What the previous layout found out about the targets of `target-counter()` and the like.
    known: std::rc::Rc<super::references::References>,
    /// The counters at every element with an `id` (the first with that `id`), in scope at the
    /// start of its content.
    pub recorded_counters: HashMap<String, HashMap<String, Vec<i64>>>,
    /// The values of `string-set` of the elements whose named strings read counters, by the
    /// opaque address of the element: the `counter()` and `counters()` are the text that they
    /// have at the element, which is gone once the pages are made.
    pub counted_strings: HashMap<usize, crate::style::properties::generated::StringSet>,
    /// Whether the content of some element reads a target that the document has to be laid out
    /// again for.
    pub uses_references: bool,
    /// Every reference that was read, see [`ReferenceRuns::seen`](super::references::ReferenceRuns).
    seen_references: Vec<super::references::ReferenceSpan>,
    /// Whether nothing is known of the targets yet (the first layout): references then read
    /// placeholders (`References::placeholder`).
    provisional: bool,
    /// The styles computed so far, with the style of their parent, by what they were computed
    /// from.
    style_cache: rustc_hash::FxHashMap<StyleKey, (ComputedValues, ComputedValues)>,
    /// What is kept between the elements to match the selectors of `styles`.
    matching: MatchingState,
}

/// What the style of an element is computed from, apart from its `style` attribute and its
/// presentational hints: the style of its parent (by the addresses of its structs), the rules
/// that match it with their specificity, the inputs that depend on the element (whether it is the
/// root, a MathML element or a `th`, and whether its box parent does not wrap or is a flex or
/// grid container) and its `lang`. Elements with the same key get the same style, which shares
/// all its structs, as browsers share the styles of siblings and cousins.
#[derive(Debug, PartialEq, Eq, Hash)]
struct StyleKey {
    parent: [usize; 14],
    rules: Vec<(u32, u32)>,
    flags: [bool; 6],
    lang: Option<Box<str>>,
}

impl FlowConstructor {
    /// Records the `vertical-align` of an inline-level element together with the metrics of its
    /// parent's font, which `sub`, `super`, `middle` and `text-top`/`text-bottom` refer to.
    fn record_vertical_align(&mut self, node: &DomRef) {
        use crate::style::properties::computed::VerticalAlign;
        let Some(style) = NodeData::style(node) else { return };
        let display = style.box_.display;
        if style.box_.vertical_align == VerticalAlign::Baseline
            || !(display == Display::Inline || display.is_atomic_inline())
        {
            return;
        }
        let (Some(LayoutEntity(entity)), Some(parent)) = (node.layout_entity(), node.parent())
        else {
            return;
        };
        let Some(parent_style) = NodeData::style(&parent) else { return };
        // (an image is made an atomic inline-level box in its entity only)
        let atomic = self
            .entity_constructor
            .world
            .read_storage::<ComputedValues>()
            .get(entity)
            .is_some_and(|style| style.box_.display.is_atomic_inline());
        let step = self.entity_constructor.align_step(&style, &parent_style, atomic);
        let _ = self
            .entity_constructor
            .world
            .write_storage::<components::ElementAlign>()
            .insert(entity, components::ElementAlign(step));
    }

    /// Gives the constructor what a previous layout found out about the targets of
    /// `target-counter()`, `target-counters()` and `target-text()`.
    pub fn set_known_references(&mut self, known: std::rc::Rc<super::references::References>, provisional: bool) {
        self.known = known;
        self.provisional = provisional;
    }

    /// The text runs that references made (see [`ReferenceRuns`](super::references::ReferenceRuns)).
    pub fn take_reference_runs(&mut self) -> super::references::ReferenceRuns {
        let constructor = &mut self.entity_constructor;
        // (the text nodes that are left made no run: they are not displayed)
        constructor.reference_texts.clear();
        let mut runs = std::mem::take(&mut constructor.reference_runs);
        runs.seen = std::mem::take(&mut self.seen_references);
        runs
    }

    pub fn new(world: World, stylesheet_base_dir: PathBuf) -> Self {
        Self::with_styles(world, stylesheet_base_dir, Default::default())
    }

    /// A constructor that uses the given style sheets (which include the ones of the user agent).
    fn with_styles(world: World, stylesheet_base_dir: PathBuf, styles: Styles) -> Self {
        FlowConstructor {
            styles,
            stylesheet_base_dir: stylesheet_base_dir.clone(),
            entity_constructor: EntityConstructor::new(world, stylesheet_base_dir.clone()),
            inside_replaced: None,
            svg_roots: None,
            islands: vec![],
            island_root: None,
            counters: Default::default(),
            footnote_whitespace: None,
            known: Default::default(),
            recorded_counters: HashMap::new(),
            counted_strings: HashMap::new(),
            uses_references: false,
            seen_references: vec![],
            provisional: false,
            style_cache: Default::default(),
            matching: Default::default(),
        }
    }

    /// A constructor for the content of a `foreignObject`: it works on the style sheets of the
    /// document that the element is in and on its fonts. `islands` are the ones found so far.
    pub fn for_island(
        world: World,
        stylesheet_base_dir: PathBuf,
        styles: Styles,
        fonts: FontMap,
        island: (DomRef, f32, f32),
        islands: Vec<IslandSpec>,
    ) -> Self {
        let mut constructor = FlowConstructor::with_styles(world, stylesheet_base_dir, styles);
        *constructor.entity_constructor.world.write_resource::<FontMap>() = fonts;
        constructor.use_document_fonts();
        constructor.island_root = Some(island);
        constructor.islands = islands;
        constructor
    }

    /// Uses the fonts of the style sheets that were read (their `@font-face` rules).
    pub fn use_document_fonts(&mut self) {
        let fonts = self.styles.font_context();
        self.entity_constructor.set_fonts(fonts);
        self.entity_constructor.set_counter_styles(self.styles.counter_styles());
    }

    /// Takes the style sheets and the `foreignObject` elements out of the constructor.
    pub fn take_shared(&mut self) -> (Styles, Vec<IslandSpec>) {
        (std::mem::replace(&mut self.styles, Styles::empty()), std::mem::take(&mut self.islands))
    }

    /// The image of an `<svg>` element: its contents are drawn as vector graphics.
    fn svg_image(
        &mut self,
        node: &DomRef,
        style: &ComputedValues,
    ) -> Option<crate::image::LoadedImage> {
        let roots = self
            .svg_roots
            .get_or_insert_with(|| crate::svg_dom::svg_roots(node))
            .clone();
        if self.styles.has_container_rules() {
            // (the element can refer to one that comes later in the document)
            roots.iter().for_each(|root| self.ensure_style(root));
        }
        let family = style
            .font
            .font_family
            .iter()
            .map(|family| match family {
                crate::style::properties::specified::FontFamily::SansSerif => "sans-serif".to_owned(),
                crate::style::properties::specified::FontFamily::Serif => "serif".to_owned(),
                crate::style::properties::specified::FontFamily::Monospace => "monospace".to_owned(),
                crate::style::properties::specified::FontFamily::Math => "math".to_owned(),
                crate::style::properties::specified::FontFamily::Named(name) => {
                    format!("\"{}\"", name.replace('"', ""))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        // (the SVG elements of the page are painted in sRGB, or in inks)
        let color = match color_to_paint(style.appearance.color) {
            crate::style::properties::computed::PaintColor::Cmyk(color) => {
                let [cyan, magenta, yellow, black] = color.components();
                format!("device-cmyk({cyan} {magenta} {yellow} {black})")
            }
            color => {
                let color = color.map_to_srgb();
                format!("rgb({}, {}, {})", color.red, color.green, color.blue)
            }
        };
        let inherited = crate::svg_dom::Inherited {
            color: Some(color),
            font_family: Some(family),
            font_size: Some(format!("{}px", style.sizing.font_size.to_px())),
        };
        let document =
            crate::svg_dom::document(node, &roots, &self.styles, &inherited, &mut self.islands);
        match crate::image::svg_from_dom(
            &document,
            &self.stylesheet_base_dir,
            &self.entity_constructor.fonts,
            style.sizing.font_size.to_px(),
            match &node.html_data {
                ParsedData::Element(element) => !element
                    .attributes
                    .borrow()
                    .iter()
                    .any(|(name, _)| (*name.local).eq_ignore_ascii_case("viewBox")),
                _ => false,
            },
        ) {
            Ok(image) => {
                if let crate::image::LoadedImage::Svg(svg) = &image {
                    foreign_sizes(svg.tree.root(), &mut self.islands);
                }
                Some(image)
            }
            Err(error) => {
                log::warn!("cannot draw an <svg> element: {}", error);
                None
            }
        }
    }

    /// Computes the style of the node from the rules of the style sheets and the style of its
    /// parent.
    fn compute_style(&mut self, node: &DomRef) {
        match &node.clone().into_element_ref() {
            Some(element_ref) => {
                element_ref.resolve_math_accents();
                let parent_style = element_ref
                    .as_node()
                    .parent()
                    .and_then(|parent| NodeData::style(&parent));
                // (the box that the element is a child of is the one of the closest ancestor
                // that has a box)
                let box_parent_style = {
                    let mut ancestor = element_ref.as_node().parent();
                    let mut found = parent_style.clone();
                    while let Some(current) = ancestor {
                        match NodeData::style(&current) {
                            Some(style) if style.box_.display == Display::Contents => {
                                ancestor = current.parent();
                                found = ancestor.as_ref().and_then(|parent| NodeData::style(parent));
                            }
                            _ => break,
                        }
                    }
                    found
                };
                let parent_is_flex_or_grid = box_parent_style
                    .as_ref()
                    .is_some_and(|style| style.box_.display.is_flex_or_grid());
                let parent_nowrap = box_parent_style.as_ref().is_some_and(|parent| !parent.text.white_space.wraps());
                let parent_style = parent_style.unwrap_or_default();
                let is_mathml = element_ref.name.ns == ns!(mathml);
                let is_math_cell = is_mathml && element_ref.name.local == local_name!("mtd");
                let is_th = element_ref.name.ns == ns!(html) && element_ref.name.local == local_name!("th");
                // the root element is the one without a parent element (its parent is the document)
                let is_root = element_ref
                    .as_node()
                    .parent()
                    .map_or(true, |parent| parent.into_element_ref().is_none());
                let matched = self.styles.matching_rules(element_ref, None, &mut self.matching);
                let inline_style = element_ref
                    .attributes
                    .borrow()
                    .get(&QualName::new(None, ns!(), local_name!("style")))
                    .map(|attr| {
                        let dir = &self.stylesheet_base_dir;
                        crate::style::url_context::with(dir, dir, || PropertyDeclarationBlock::parse_inline(&attr.value))
                    });
                // the `width` and `height` attributes of an image are presentational hints: they
                // rank below all the rules of the author
                let size_hint = image_size_hint(element_ref)
                    .or_else(|| table_hint(node, element_ref))
                    .or_else(|| list_type_hint(node, element_ref))
                    .or_else(|| gauge_hint(element_ref))
                    .or_else(|| math_hint(element_ref));
                // the language of the element, inherited from the parent unless it has its own
                // (`xml:lang` wins over `lang`)
                let lang = {
                    let attributes = element_ref.attributes.borrow();
                    attributes
                        .get(&QualName::new(None, ns!(xml), local_name!("lang")))
                        .or_else(|| attributes.get(&QualName::new(None, ns!(), local_name!("lang"))))
                        .map(|attr| Box::<str>::from(&*attr.value))
                };
                let island = self.island_root.as_ref().is_some_and(|(root, _, _)| root == node);
                // Elements with the same parent style and the same rules get the same style (see
                // `StyleKey`); the `style` attribute and the presentational hints are not part
                // of the key, so the styles of the elements that have them are not shared.
                let key = (inline_style.is_none() && size_hint.is_none() && !island).then(|| StyleKey {
                    parent: parent_style.identity(),
                    rules: matched.iter().map(|&(index, specificity)| (index as u32, specificity)).collect(),
                    flags: [is_root, is_mathml, is_math_cell, is_th, parent_nowrap, parent_is_flex_or_grid],
                    lang: lang.clone(),
                });
                if let Some((_, style)) = key.as_ref().and_then(|key| self.style_cache.get(key)) {
                    element_ref.as_node().set_style(style.clone());
                    return;
                }

                let mut style_builder = StyleBuilder::new(parent_style.clone());
                if is_mathml {
                    style_builder.with_math_fonts(self.entity_constructor.fonts.clone());
                }
                if is_math_cell {
                    style_builder.math_cell_padding();
                }
                if is_th {
                    style_builder.table_header_alignment();
                }
                if is_root {
                    style_builder = style_builder.root();
                }
                // The cascade applies the declarations in ascending order of priority: those of
                // the user agent, of the author's rules, and of the `style` attribute, then the
                // `!important` ones of the author and finally the ones of the user agent. Rules
                // of one origin go by specificity; the stable sort keeps the source order of rules
                // with equal specificity, so later rules still win.
                let mut matched_rules: Vec<_> = matched
                    .iter()
                    .map(|&(index, specificity)| (self.styles.is_user_agent_rule(index), specificity, self.styles.rule(index)))
                    .collect();
                matched_rules.sort_by_key(|&(user_agent, specificity, _)| (!user_agent, specificity));
                let cascade = cascade_declarations(&matched_rules, size_hint.as_ref(), inline_style.as_ref());
                style_builder.apply_cascade(cascade.iter().copied());
                let mut style = style_builder.build();
                if parent_nowrap {
                    std::sync::Arc::make_mut(&mut style.box_).parent_nowrap = true;
                }
                if parent_is_flex_or_grid {
                    style.blockify();
                }
                // the content of a `foreignObject` is a block of the size of the element
                if let Some((root, width, height)) = &self.island_root {
                    if root == node {
                        std::sync::Arc::make_mut(&mut style.box_).display = Display::Block;
                        let position = std::sync::Arc::make_mut(&mut style.position);
                        position.width = Px(*width).into();
                        position.height = Px(*height).into();
                    }
                }
                if let Some(lang) = &lang {
                    std::sync::Arc::make_mut(&mut style.font).lang =
                        crate::style::properties::computed::Language::from_tag(lang);
                }
                if let Some(key) = key {
                    // (the parent is kept so that the addresses of its structs, which are in the
                    // key, are not reused for other structs)
                    self.style_cache.insert(key, (parent_style, style.clone()));
                }
                element_ref.as_node().set_style(style);
            }
            _ => {
                let parent_style = node.parent().and_then(|parent| NodeData::style(&parent));
                let style = StyleBuilder::new(parent_style.unwrap_or_default()).build();
                node.set_style(style);
            }
        }

    }

    /// The style of the `::before` or `::after` of an element, if it has a box: the rules that
    /// match the pseudo-element are cascaded on top of the style of the element, and `content`
    /// has to be a value other than `normal` and `none`.
    fn pseudo_style(
        &mut self,
        element: &crate::tree::ElementRef,
        element_style: &ComputedValues,
        pseudo: PseudoElement,
    ) -> Option<ComputedValues> {
        let mut matched_rules: Vec<_> = self
            .styles
            .matching_rules(element, Some(pseudo), &mut self.matching)
            .into_iter()
            .map(|(index, specificity)| (self.styles.is_user_agent_rule(index), specificity, self.styles.rule(index)))
            .collect();
        if matched_rules.is_empty() {
            return None;
        }
        matched_rules.sort_by_key(|&(user_agent, specificity, _)| (!user_agent, specificity));
        let cascade = cascade_declarations(&matched_rules, None, None);
        let mut style_builder = StyleBuilder::new(element_style.clone());
        style_builder.apply_cascade(cascade.iter().copied());
        let mut style = style_builder.build();
        if style.box_.display == Display::None
            || !matches!(style.generated.content, crate::style::properties::generated::Content::Items(_))
        {
            return None;
        }
        if element_style.box_.display.is_flex_or_grid() {
            style.blockify();
        }
        Some(style)
    }

    /// `<wbr>` is a break opportunity: it gets a zero width space as its text, which the line
    /// breaking algorithm takes as one (class ZW) and which has no width and no glyph.
    /// https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-wbr-element
    fn fill_word_break_opportunity(&mut self, node: &DomRef) {
        let Some(element) = node.clone().into_element_ref() else { return };
        if element.name.ns != ns!(html) || &*element.name.local != "wbr" || TreeLinked::first_child(node).is_some() {
            return;
        }
        node.append(DomRef::new(NodeData::from_html_data(ParsedData::Text(std::cell::RefCell::new(
            "\u{200B}".to_owned(),
        )))));
    }

    /// Adds the nodes of the `::before` and `::after` of an element to the tree, as its first and
    /// last child. Their text is put together when they are reached, because it can depend on
    /// counters that the content before them changes.
    fn generate_pseudo_elements(&mut self, node: &DomRef) {
        let Some(element) = node.clone().into_element_ref() else { return };
        let Some(style) = NodeData::style(node) else { return };
        // no box, no generated content; and replaced elements and the elements of other
        // languages than HTML have no children to put it before or after
        const REPLACED: &[&str] = &[
            "img", "input", "br", "hr", "canvas", "iframe", "object", "embed", "video", "audio",
            "textarea", "select", "meter", "progress", "wbr",
        ];
        if element.pseudo_element().is_some()
            || style.box_.display == Display::None
            || element.name.ns != ns!(html)
            || REPLACED.contains(&&*element.name.local)
        {
            return;
        }
        for pseudo in [PseudoElement::Before, PseudoElement::After] {
            let Some(pseudo_style) = self.pseudo_style(&element, &style, pseudo) else { continue };
            let pseudo_node = DomRef::new(NodeData::from_html_data(ParsedData::Element(ElementData::pseudo(pseudo))));
            pseudo_node.set_style(pseudo_style);
            match (pseudo, TreeLinked::first_child(node)) {
                (PseudoElement::Before, Some(first)) => first.insert_before(pseudo_node),
                _ => node.append(pseudo_node),
            }
        }
    }

    /// The pieces that the `content` of a pseudo-element with the style `style` of the element
    /// `origin` is made of, at the place that the counters have reached.
    fn content_pieces(&mut self, origin: Option<&crate::tree::ElementRef>, style: &ComputedValues) -> Vec<ContentPiece> {
        use crate::style::properties::generated::{Content, ContentItem};
        let Content::Items(items) = &style.generated.content else { return vec![] };
        let lang = style.font.lang.tag().unwrap_or("").to_owned();
        use super::references::{Reading, ReferenceSpan, References};
        let mut pieces = vec![];
        let mut text = String::new();
        let mut spans: Vec<ReferenceSpan> = vec![];
        let counter_styles = self.styles.counter_styles();
        let bound = |style: &crate::style::counter_style::CounterStyleRef| crate::style::counter_style::BoundStyle {
            style: style.clone(),
            styles: counter_styles.clone(),
        };
        // a reference: what is known of its target, or, in the first layout, a placeholder
        let reference = |this: &mut Self,
                         text: &mut String,
                         spans: &mut Vec<ReferenceSpan>,
                         target: &crate::style::properties::generated::LinkTarget,
                         reading: Reading| {
            this.uses_references = true;
            let id = this.target_of(origin, target);
            let start = text.len();
            if this.provisional && id.as_ref().is_some_and(|id| !this.known.0.contains_key(id)) {
                text.push_str(&References::placeholder(&reading));
            } else {
                text.push_str(&this.known.read(id.as_deref(), &reading));
            }
            let span = ReferenceSpan { range: start..text.len(), id, reading };
            this.seen_references.push(span.clone());
            spans.push(span);
        };
        for item in items {
            match item {
                ContentItem::String(string) => text.push_str(string),
                ContentItem::Url(image) => {
                    if !text.is_empty() {
                        pieces.push(ContentPiece::Text(std::mem::take(&mut text), std::mem::take(&mut spans)));
                    }
                    pieces.push(ContentPiece::Image(image.clone()));
                }
                ContentItem::Leader(pattern) => {
                    if !text.is_empty() {
                        pieces.push(ContentPiece::Text(std::mem::take(&mut text), std::mem::take(&mut spans)));
                    }
                    pieces.push(ContentPiece::Leader(pattern.clone()));
                }
                ContentItem::Counter(name, counter_style) => {
                    text.push_str(&bound(counter_style).format(self.counters.value(name)))
                }
                ContentItem::Counters(name, separator, counter_style) => {
                    let values: Vec<String> = self
                        .counters
                        .values(name)
                        .into_iter()
                        .map(|value| bound(counter_style).format(value))
                        .collect();
                    text.push_str(&values.join(separator));
                }
                ContentItem::Attr(name, fallback) => {
                    let key = QualName::new(None, ns!(), html5ever::LocalName::from(name.to_ascii_lowercase()));
                    let attributes = origin.map(|element| element.attributes.borrow());
                    match attributes.as_ref().and_then(|attributes| attributes.get(&key)) {
                        Some(attribute) => text.push_str(&attribute.value),
                        None => text.push_str(fallback.as_deref().unwrap_or("")),
                    }
                }
                ContentItem::TargetCounter(target, name, counter_style) => {
                    reference(self, &mut text, &mut spans, target, Reading::Counter(name.clone(), bound(counter_style)))
                }
                ContentItem::TargetCounters(target, name, separator, counter_style) => reference(
                    self,
                    &mut text,
                    &mut spans,
                    target,
                    Reading::Counters(name.clone(), separator.clone(), bound(counter_style)),
                ),
                ContentItem::TargetText(target) => reference(self, &mut text, &mut spans, target, Reading::Text),
                ContentItem::OpenQuote => text.push_str(&self.counters.open_quote(&style.text.quotes, &lang, true)),
                ContentItem::NoOpenQuote => text.push_str(&self.counters.open_quote(&style.text.quotes, &lang, false)),
                ContentItem::CloseQuote => text.push_str(&self.counters.close_quote(&style.text.quotes, &lang, true)),
                ContentItem::NoCloseQuote => text.push_str(&self.counters.close_quote(&style.text.quotes, &lang, false)),
            }
        }
        if !text.is_empty() {
            pieces.push(ContentPiece::Text(text, spans));
        } else if !spans.is_empty() {
            // (references whose text is empty make no text run that could be patched)
            self.entity_constructor.reference_runs.patchable = false;
        }
        pieces
    }

    /// The `id` that the link of `target` points at, for the element `origin`.
    fn target_of(
        &self,
        origin: Option<&crate::tree::ElementRef>,
        target: &crate::style::properties::generated::LinkTarget,
    ) -> Option<String> {
        use crate::style::properties::generated::LinkTarget;
        let url = match target {
            LinkTarget::Url(url) => url.clone(),
            LinkTarget::Attr(name) => {
                let key = QualName::new(None, ns!(), html5ever::LocalName::from(name.to_ascii_lowercase()));
                let attributes = origin?.attributes.borrow();
                attributes.get(&key)?.value.to_string()
            }
        };
        super::references::References::fragment(&url).map(str::to_owned)
    }

    /// The text of the `content` (the images do not count), as the text of a marker.
    fn content_text(&mut self, origin: Option<&crate::tree::ElementRef>, style: &ComputedValues) -> String {
        self.content_pieces(origin, style)
            .into_iter()
            .filter_map(|piece| match piece {
                ContentPiece::Text(text, spans) => {
                    // (the text of a marker or of a footnote call is not patched)
                    if !spans.is_empty() {
                        self.entity_constructor.reference_runs.patchable = false;
                    }
                    Some(text)
                }
                ContentPiece::Image(_) | ContentPiece::Leader(_) => None,
            })
            .collect()
    }

    /// Puts the `content` of a pseudo-element together and adds it as its children: text, and
    /// the images as replaced inline boxes.
    fn fill_pseudo_element(&mut self, node: &DomRef, style: &ComputedValues) {
        let origin = node.parent().and_then(|parent| parent.into_element_ref());
        for piece in self.content_pieces(origin.as_ref(), style) {
            match piece {
                ContentPiece::Text(text, spans) => {
                    let text_node = DomRef::new(NodeData::from_html_data(ParsedData::Text(std::cell::RefCell::new(text))));
                    if !spans.is_empty() {
                        self.entity_constructor.reference_texts.push((text_node.clone(), spans));
                    }
                    node.append(text_node);
                }
                ContentPiece::Leader(pattern) => {
                    // an inline box with a zero-width placeholder, which the line is filled for
                    // where the lines are made (see `LineBoxCreator`)
                    let name = QualName::new(None, ns!(), html5ever::LocalName::from(GENERATED_LEADER));
                    let span = DomRef::new(NodeData::from_html_data(ParsedData::Element(ElementData {
                        name: QualName::new(None, ns!(html), local_name!("span")),
                        attributes: std::cell::RefCell::new(
                            [(name.clone(), Attribute { name, value: pattern.as_str().into() })].into_iter().collect(),
                        ),
                        template_contents: None,
                    })));
                    let mut span_style = StyleBuilder::new(style.clone()).build();
                    std::sync::Arc::make_mut(&mut span_style.box_).display = Display::Inline;
                    span.set_style(span_style);
                    span.append(DomRef::new(NodeData::from_html_data(ParsedData::Text(std::cell::RefCell::new(
                        "\u{2060}".to_owned(),
                    )))));
                    node.append(span);
                }
                ContentPiece::Image(url) => {
                    let Some(image) = url.load().cloned() else { continue };
                    // the image is handed over under a name that no `src` can have
                    let src = format!("umbruch-content-image:{}", self.entity_constructor.images.len());
                    self.entity_constructor.images.insert(src.clone(), Some(image));
                    let attribute = |name: &str, value: &str| {
                        let name = QualName::new(None, ns!(), html5ever::LocalName::from(name));
                        (name.clone(), Attribute { name, value: value.into() })
                    };
                    let img = DomRef::new(NodeData::from_html_data(ParsedData::Element(ElementData {
                        name: QualName::new(None, ns!(html), local_name!("img")),
                        attributes: std::cell::RefCell::new([attribute("src", &src), attribute(GENERATED_IMAGE, "")].into_iter().collect()),
                        template_contents: None,
                    })));
                    // (not an element of the document: the rules of the document are not for it)
                    let mut img_style = StyleBuilder::new(style.clone()).build();
                    std::sync::Arc::make_mut(&mut img_style.box_).display = Display::Inline;
                    img.set_style(img_style);
                    node.append(img);
                }
            }
        }
    }

    /// The style of the `::marker` of a list item, if a rule is about it: the rules that match
    /// are cascaded on top of the style of the item.
    /// For the marker of a `::before` or `::after` that is a list item, `element` is the element
    /// that has it and `outer` tells which one it is.
    fn marker_style(
        &self,
        element: &crate::tree::ElementRef,
        outer: Option<PseudoElement>,
        item_style: &ComputedValues,
    ) -> Option<ComputedValues> {
        let mut matched_rules: Vec<_> = self
            .styles
            .rules_iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                match outer {
                    None => rule.matching_pseudo_specificity(element, PseudoElement::Marker),
                    Some(outer) => rule.matching_nested_pseudo_specificity(element, outer, PseudoElement::Marker),
                }
                .map(|specificity| (self.styles.is_user_agent_rule(index), specificity, rule))
            })
            .collect();
        if matched_rules.is_empty() {
            return None;
        }
        matched_rules.sort_by_key(|&(user_agent, specificity, _)| (!user_agent, specificity));
        let cascade = cascade_declarations(&matched_rules, None, None);
        let mut style_builder = StyleBuilder::new(item_style.clone());
        style_builder.default_unicode_bidi(crate::style::properties::specified::UnicodeBidi::Isolate);
        style_builder.apply_cascade(cascade.iter().copied());
        Some(style_builder.build())
    }

    /// Prepares the marker of a list item that is reached: the `::marker` can change the
    /// counters of the item and its `content` can use them. What it says about the text and the
    /// style of an outside marker is handed to the entity of the item; an inside marker is
    /// inline content at the start of the item, a node of the tree.
    fn prepare_marker(&mut self, node: &DomRef, style: &ComputedValues) {
        use crate::style::properties::specified::{ListStylePosition, ListStyleType};
        self.entity_constructor.marker = None;
        let Some(element) = node.clone().into_element_ref() else { return };
        if style.box_.display != Display::ListItem {
            return;
        }
        // The marker of a `::before` or `::after` that is a list item is not addressed by the
        // `::marker` rules of the document, only by `::before::marker` and `::after::marker`
        // (`origin` is the element that has the pseudo-element, which `attr()` reads).
        let (origin, outer) = match element.pseudo_element() {
            Some(outer) => (node.parent().and_then(|parent| parent.into_element_ref()), Some(outer)),
            None => (Some(element.clone()), None),
        };
        let marker_style = origin.as_ref().and_then(|origin| self.marker_style(origin, outer, style));
        let element = origin.unwrap_or(element);
        let mut text = MarkerText::Default;
        if let Some(marker_style) = &marker_style {
            // (the counters that the marker makes are the ones of the item, whose parent is the
            // parent of the counters' creator)
            let parent = node.parent().map_or(0, |parent| crate::tree::GetOpaqueNode::get_opaque(&parent).0);
            self.counters.apply_to_current(parent, marker_style);
            text = match &marker_style.generated.content {
                crate::style::properties::generated::Content::Normal => MarkerText::Default,
                crate::style::properties::generated::Content::None => MarkerText::Hidden,
                crate::style::properties::generated::Content::Items(_) => {
                    MarkerText::Explicit(self.content_text(Some(&element), marker_style))
                }
            };
        }

        if style.appearance.list_style_position == ListStylePosition::Inside {
            let is_string = matches!(style.appearance.list_style_type, ListStyleType::String(_));
            let marker_text = match &text {
                MarkerText::Explicit(text) => Some(text.clone()),
                MarkerText::Hidden => None,
                // the marker of the type, and a space after it unless it is a text
                MarkerText::Default => style
                    .appearance
                    .list_style_type
                    .marker_text(self.counters.value("list-item"), &self.styles.counter_styles())
                    .map(|text| if is_string { text } else { text + " " }),
            };
            if let Some(text) = marker_text.filter(|text| !text.is_empty()) {
                self.insert_inside_marker(node, style, marker_style, text);
            }
            // (nothing is drawn outside of the item)
            self.entity_constructor.marker = Some(MarkerOverride { style: style.clone(), text: MarkerText::Hidden });
        } else if let Some(style) = marker_style {
            self.entity_constructor.marker = Some(MarkerOverride { style, text });
        }
    }

    /// Adds the marker of a list item that is inside as an inline box at its start.
    fn insert_inside_marker(
        &mut self,
        node: &DomRef,
        item_style: &ComputedValues,
        marker_style: Option<ComputedValues>,
        text: String,
    ) {
        use crate::style::properties::specified::{Direction, UnicodeBidi};
        // `::marker { unicode-bidi: isolate }` of the style sheet of browsers, which the document
        // can override: the text of the item does not mix with the marker
        let mut style = marker_style.unwrap_or_else(|| {
            let mut style = StyleBuilder::new(item_style.clone());
            style.default_unicode_bidi(UnicodeBidi::Isolate);
            style.build()
        });
        {
            // the content is the text of the node, and the counters were counted already
            let marker_box = std::sync::Arc::make_mut(&mut style.box_);
            marker_box.display = Display::Inline;
            // (in left-to-right text only a marker with right-to-left characters could mix with the
            // text, so the others need no control characters)
            if marker_box.unicode_bidi == UnicodeBidi::Isolate
                && style.text.direction == Direction::Ltr
                && !unicode_bidi::BidiInfo::new(&text, None).has_rtl()
            {
                marker_box.unicode_bidi = UnicodeBidi::Normal;
            }
            style.generated = Default::default();
        }
        let marker = DomRef::new(NodeData::from_html_data(ParsedData::Element(ElementData::pseudo(PseudoElement::Marker))));
        marker.set_style(style);
        marker.append(DomRef::new(NodeData::from_html_data(ParsedData::Text(std::cell::RefCell::new(text)))));
        match TreeLinked::first_child(node) {
            Some(first) => first.insert_before(marker),
            None => node.append(marker),
        }
    }

    /// Initially only extract notes whose calls are in ordinary horizontal block and inline
    /// flow. Leave the body in place in formatting contexts that cannot report a call's page.
    fn can_place_footnote(&self, node: &DomRef, style: &ComputedValues) -> bool {
        use crate::style::properties::computed::ColumnWidth;
        use crate::style::properties::specified::{ColumnCount, Float, WritingMode};

        if style.page.float != Float::Footnote
            || !matches!(style.box_.display, Display::Inline | Display::Block)
            || style.box_.position.is_out_of_flow()
            || style.text.writing_mode != WritingMode::HorizontalTb
            || self.island_root.is_some()
            || self.footnote_whitespace.is_some()
        {
            return false;
        }
        let ParsedData::Element(element) = &node.html_data else { return false };
        if element.name.ns != ns!(html)
            || matches!(&*element.name.local, "html" | "body" | "img" | "canvas" | "iframe" | "object" | "embed" | "video" | "input" | "br")
        {
            return false;
        }
        let mut ancestor = node.parent();
        let mut has_element_parent = false;
        while let Some(parent) = ancestor {
            if let Some(style) = NodeData::style(&parent) {
                if matches!(parent.html_data, ParsedData::Element(_)) {
                    has_element_parent = true;
                }
                // (the header and the footer rows of a table are repeated: their calls would be
                // on every page)
                if !matches!(
                    style.box_.display,
                    Display::Inline
                        | Display::Block
                        | Display::ListItem
                        | Display::Contents
                        | Display::Table
                        | Display::TableRowGroup
                        | Display::TableRow
                        | Display::TableCell
                        | Display::TableCaption
                        | Display::Grid
                        | Display::Flex
                ) || style.box_.position.is_out_of_flow()
                    || !matches!(style.page.float, Float::None)
                    || style.text.writing_mode != WritingMode::HorizontalTb
                    || style.position.height != GenericSize::Auto
                    || !style.position.max_height.fits_content()
                    || style.box_.aspect_ratio.ratio.is_some()
                {
                    return false;
                }
                // The calls in the columns of a container that is split over pages are the ones of
                // the page of the fragment of it (a container of a height of its own is one box that
                // the paginator does not look into).
                let has_columns = style.layout.column_count != ColumnCount::Auto || style.layout.column_width != ColumnWidth::Auto;
                if has_columns && (style.box_.display != Display::Block || !style.position.min_height.fits_content()) {
                    return false;
                }
            }
            ancestor = parent.parent();
        }
        has_element_parent
    }

    fn prepare_footnote(&mut self, node: &DomRef, style: &ComputedValues) -> Entity {
        let element = node.clone().into_element_ref().expect("a footnote has an originating element");
        let parent_style = node.parent().and_then(|parent| NodeData::style(&parent)).unwrap_or_default();
        let call_style = self.pseudo_style(&element, style, PseudoElement::FootnoteCall);
        let (mut call_style, text) = call_style
            .map(|style| {
                let text = self.content_text(Some(&element), &style);
                (style, text)
            })
            .filter(|(_, text)| !text.trim().is_empty())
            // Even a suppressed call needs a position for assigning the body to a page.
            .unwrap_or_else(|| (StyleBuilder::new(parent_style.clone()).build(), components::FootnoteCall::SUPPRESSED_TEXT.into()));
        let call_box = Arc::make_mut(&mut call_style.box_);
        call_box.display = Display::Inline;
        call_box.position = PositionSpec::Static;
        let LayoutEntity(call) = self.entity_constructor.build_text_entity(call_style.clone(), &text);
        if call_style.box_.vertical_align != crate::style::properties::computed::VerticalAlign::Baseline {
            let step = self.entity_constructor.align_step(&call_style, &parent_style, false);
            self.entity_constructor.world.write_storage::<components::VerticalAlignment>()
                .insert(call, components::VerticalAlignment(vec![step])).unwrap();
        }

        if let Some(marker_style) = self.pseudo_style(&element, style, PseudoElement::FootnoteMarker) {
            let marker = DomRef::new(NodeData::from_html_data(ParsedData::Element(ElementData::pseudo(PseudoElement::FootnoteMarker))));
            marker.set_style(marker_style);
            match TreeLinked::first_child(node) {
                Some(first) => first.insert_before(marker),
                None => node.append(marker),
            }
        }
        let visible = text != components::FootnoteCall::SUPPRESSED_TEXT;
        self.footnote_whitespace = Some((
            node.clone(),
            !visible && self.entity_constructor.trim_next_inline_whitespace,
            if visible {
                text.chars().last().is_some_and(char::is_alphanumeric)
            } else {
                self.entity_constructor.in_word
            },
        ));
        call
    }

    /// Counts the counters of an element that is reached.
    fn enter_counters(&mut self, node: &DomRef, style: &ComputedValues, footnote: bool) {
        let parent = node.parent().map_or(0, |parent| crate::tree::GetOpaqueNode::get_opaque(&parent).0);
        let mut hints = super::counters::ListHints { footnote, ..Default::default() };
        if let ParsedData::Element(data) = &node.html_data {
            if data.name.ns == ns!(html) {
                let integer = |name| {
                    data.attributes
                        .borrow()
                        .get(&QualName::new(None, ns!(), name))
                        .and_then(|attribute| attribute.value.trim().parse::<i64>().ok())
                };
                match &*data.name.local {
                    "ol" | "ul" | "menu" => {
                        hints.resets_list_item = true;
                        hints.start = integer(local_name!("start"));
                    }
                    "li" => {
                        hints.value = integer(local_name!("value"));
                    }
                    _ => {}
                }
            }
        }
        self.counters.enter(parent, style, hints);
        self.count_strings(node, style);
        if let ParsedData::Element(data) = &node.html_data {
            let id = data
                .attributes
                .borrow()
                .get(&QualName::new(None, ns!(), local_name!("id")))
                .map(|attribute| attribute.value.to_string())
                .filter(|id| !id.is_empty());
            if let Some(id) = id {
                let snapshot = self.counters.snapshot();
                self.recorded_counters.entry(id).or_insert(snapshot);
            }
        }
    }

    /// Writes out the `counter()` and `counters()` of the `string-set` of an element whose
    /// counters were just counted (CSS GCPM 3, 1.1: the values are those of the counters at the
    /// element, as for its `::before`).
    fn count_strings(&mut self, node: &DomRef, style: &ComputedValues) {
        use crate::style::properties::generated::{StringPart, StringSet};
        let strings = &style.generated.string_set.0;
        // (`page` and `pages` are the numbers of the pages, which are written out when the
        // pages are made)
        let document_counter = |counter: &str| counter != "page" && counter != "pages";
        let counts = |part: &StringPart| match part {
            StringPart::Counter(counter, _) | StringPart::Counters(counter, _, _) => document_counter(counter),
            _ => false,
        };
        if !strings.iter().any(|(_, parts)| parts.iter().any(counts)) {
            return;
        }
        let counter_styles = self.styles.counter_styles();
        let bound = |style: &crate::style::counter_style::CounterStyleRef| crate::style::counter_style::BoundStyle {
            style: style.clone(),
            styles: counter_styles.clone(),
        };
        let resolved = strings
            .iter()
            .map(|(name, parts)| {
                let parts = parts
                    .iter()
                    .map(|part| match part {
                        StringPart::Counter(counter, counter_style) if document_counter(counter) => {
                            StringPart::String(bound(counter_style).format(self.counters.value(counter)))
                        }
                        StringPart::Counters(counter, separator, counter_style) if document_counter(counter) => StringPart::String(
                            self.counters
                                .values(counter)
                                .into_iter()
                                .map(|value| bound(counter_style).format(value))
                                .collect::<Vec<_>>()
                                .join(separator),
                        ),
                        other => other.clone(),
                    })
                    .collect();
                (name.clone(), parts)
            })
            .collect();
        self.counted_strings.insert(crate::tree::GetOpaqueNode::get_opaque(node).0, StringSet(resolved));
    }

    /// Computes the style of the node, and before that the one of its ancestors, if they do not
    /// have one yet.
    fn ensure_style(&mut self, node: &DomRef) {
        if NodeData::style(node).is_some() {
            return;
        }
        if let Some(parent) = node.parent() {
            self.ensure_style(&parent);
        }
        self.compute_style(node);
    }

    /// Lays out the content of a `foreignObject`: the element is the root of the document.
    pub fn construct_island(&mut self) {
        let Some((root, _, _)) = self.island_root.clone() else {
            return;
        };
        self.ensure_style(&root);
        // the style of the root was computed from the ancestors: do it again with the size
        self.compute_style(&root);
        root.traverse(self);
        // the root is the element, also when it has no block-level content: the formatting
        // context that was built last is then one of an element inside of it
        if let Some(LayoutEntity(entity)) = root.layout_entity.get() {
            *self.entity_constructor.world.write_resource::<RootNode>() = RootNode(Some(entity));
        }
    }

    /// Gives a document without a box for its root element (`html { display: none }`) an empty
    /// root, so that it is a blank page.
    pub fn ensure_root(&mut self) {
        let RootNode(root) = *self.entity_constructor.world.read_resource::<RootNode>();
        if root.is_some() {
            return;
        }
        let LayoutEntity(entity) = self.entity_constructor.build_default_entity(Default::default());
        HierarchyMut::fetch(&self.entity_constructor.world).ensure_parent(entity);
        *self.entity_constructor.world.write_resource::<RootNode>() = RootNode(Some(entity));
    }

    /// Whether the document is set from right to left: the `direction` of the root element.
    pub fn is_rtl(&self) -> bool {
        let RootNode(root) = *self.entity_constructor.world.read_resource::<RootNode>();
        let styles = self.entity_constructor.world.read_storage::<ComputedValues>();
        root.and_then(|root| styles.get(root))
            .is_some_and(|style| style.text.direction == crate::style::properties::specified::Direction::Rtl)
    }

    /// The style of the root element, which the pages inherit from.
    pub fn root_style(&self) -> ComputedValues {
        let RootNode(root) = *self.entity_constructor.world.read_resource::<RootNode>();
        let styles = self.entity_constructor.world.read_storage::<ComputedValues>();
        root.and_then(|root| styles.get(root)).cloned().unwrap_or_default()
    }

    /// The style that the root element of `dom` has with the style sheets and the viewport as they are now, before the
    /// document is constructed.
    pub fn style_of_root(&mut self, dom: &DomRef) -> ComputedValues {
        let is_element = |node: &DomRef| node.clone().into_element_ref().is_some();
        let Some(root) = std::iter::once(dom.clone()).chain(TreeLinked::children(dom)).find(is_element) else {
            return ComputedValues::default();
        };
        self.compute_style(&root);
        // (the style sheets or the viewport can still change)
        self.style_cache.clear();
        self.matching = Default::default();
        NodeData::style(&root).unwrap_or_default()
    }

    /// Resolves the styles and fonts of the margin boxes (headers and footers) of the document.
    pub fn resolve_margin_boxes(&mut self) -> MarginBoxes {
        let keys = pages::selected_names(&self.styles);
        let rtl = self.is_rtl();
        let root_style = self.root_style();
        let mut resolve = |page: &PageContext| {
            let mut resolved = vec![];
            // the margin boxes inherit from their page
            let page_style = pages::style_of(&pages::matching_rules(&self.styles, page), &root_style);
            for kind in MarginBoxKind::ALL {
                let mut style_builder = StyleBuilder::new(page_style.clone());
                let mut content = None;
                let mut text_align = None;
                let mut declarations = vec![];
                for rule in pages::matching_rules(&self.styles, page) {
                    for margin_box in rule.margin_boxes.iter().filter(|b| b.kind == kind) {
                        for declaration in margin_box.properties.declarations() {
                            if let PropertyDeclaration::Text(Text::TextAlign(align)) = declaration {
                                text_align = Some(*align);
                            }
                            declarations.push(declaration);
                        }
                        if margin_box.content.is_some() {
                            content = margin_box.content.clone();
                        }
                    }
                }
                let content = match content {
                    Some(content) if !content.is_empty() => content,
                    _ => continue,
                };
                style_builder.apply_cascade(declarations.into_iter());
                let style = style_builder.build();
                // page numbers are drawn later, but only consist of digits
                let static_text: String = content
                    .iter()
                    .filter_map(|item| match item {
                        crate::style::parse::ContentItem::String(string) => Some(string.as_str()),
                        _ => None,
                    })
                    .collect();
                // the text of the margin box is put together later (with the number of the page):
                // it takes the fonts of its clusters
                let (_, mut face) = self.entity_constructor.text_face(&style, &static_text);
                face.fallback = face.fallback.for_other_text();
                resolved.push(ResolvedMarginBox {
                    kind,
                    content,
                    face,
                    text_transform: style.text.text_transform,
                    lang: style.font.lang.clone(),
                    text_align: text_align.unwrap_or(match kind {
                        MarginBoxKind::TopCenter | MarginBoxKind::BottomCenter => TextAlign::Center,
                        MarginBoxKind::TopRight | MarginBoxKind::BottomRight
                        | MarginBoxKind::TopLeftCorner | MarginBoxKind::BottomLeftCorner => TextAlign::Right,
                        _ => TextAlign::Left,
                    }),
                    style,
                });
            }
            resolved
        };
        let mut boxes = MarginBoxes {
            pages: HashMap::new(),
            keys: keys.clone(),
            counter_styles: self.styles.counter_styles(),
            ..Default::default()
        };
        for page in pages::representative_pages(&keys, rtl, pages::Scope::Full) {
            boxes.pages.insert(page.clone(), resolve(&page));
            // the `page` counter and the label of the page: the last rule that sets a property
            // (the most specific one) decides, as for any property
            let (mut reset, mut increment, mut set) = (None, None, None);
            let mut label = None;
            for rule in pages::matching_rules(&self.styles, &page) {
                for declaration in rule.properties.declarations() {
                    if let PropertyDeclaration::Box(property) = declaration {
                        use crate::style::properties::specified::Box as BoxProperty;
                        match property {
                            BoxProperty::CounterReset(list) => reset = Some(list),
                            BoxProperty::CounterIncrement(list) => increment = Some(list),
                            BoxProperty::CounterSet(list) => set = Some(list),
                            _ => {}
                        }
                    }
                }
                if let Some(spec) = &rule.page_label {
                    label = Some(spec.clone());
                }
            }
            let ops = PageCounterOps::from_lists(reset, increment, set);
            if ops != PageCounterOps::default() {
                boxes.counters.insert(page.clone(), ops);
            }
            if let Some(label) = label {
                boxes.labels.insert(page, label);
            }
        }
        boxes
    }

    /// The world with the constructed boxes. It contains the characters that could not be
    /// rendered with any font as the `MissingGlyphs` resource.
    pub fn layout_context(mut self) -> super::components::LayoutContext {
        let missing = self.entity_constructor.font_resolver.take_missing_glyphs();
        self.entity_constructor.world.insert(missing);
        self.entity_constructor.world
    }

    /// Reads the style sheet that applies to all documents (before the ones of the document).
    pub fn read_shared_stylesheet(&mut self, shared: &super::SharedStylesheet) {
        crate::style::url_context::with(&shared.base_dir, &shared.base_dir, || {
            self.styles.parse_css_in(&shared.css, &shared.base_dir)
        })
    }

    fn read_stylesheet(&mut self, node: &DomRef) {
        if let ParsedData::Element(ElementData {
            name, attributes, ..
        }) = &node.html_data
        {
            // a style sheet for other media (`media="screen"`) is not read
            let for_this_media = attributes
                .borrow()
                .get(&QualName::new(None, ns!(), local_name!("media")))
                .map_or(true, |media| self.styles.media_matches(&media.value));
            if !for_this_media {
                return;
            }
            // a `<style>` in an `<svg>` is in the SVG namespace; its `type` says the language
            let svg_style = name == &QualName::new(None, ns!(svg), local_name!("style"));
            let css_type = attributes
                .borrow()
                .get(&QualName::new(None, ns!(), local_name!("type")))
                .is_none_or(|ty| ty.value.trim().is_empty() || ty.value.trim().eq_ignore_ascii_case("text/css"));
            if name == &QualName::new(None, ns!(html), local_name!("style")) || (svg_style && css_type) {
                for child in TreeLinked::children(node) {
                    if let ParsedData::Text(css) = &child.html_data {
                        // relative URLs in the style sheet are relative to the document
                        let dir = self.stylesheet_base_dir.clone();
                        crate::style::url_context::with(&dir, &dir, || {
                            self.styles.parse_css_in(&css.borrow(), &dir)
                        })
                    } else {
                        log::warn!("<style> element did not contain any style information.")
                    }
                }
            }
            if name == &QualName::new(None, ns!(html), local_name!("link")) {
                if let Some(Attribute { value, .. }) =
                    attributes
                        .borrow()
                        .get(&QualName::new(None, ns!(), local_name!("rel")))
                {
                    if value.as_ref() == "stylesheet" {
                        if let Some(Attribute { value, .. }) = attributes
                            .borrow()
                            .get(&QualName::new(None, ns!(), local_name!("href")))
                        {
                            self.styles
                                .add_stylesheet(value.as_ref(), &self.stylesheet_base_dir)
                        }
                    }
                }
            }
        }
    }
}

/// Reads the style sheets of the document before any style is computed: the rules of a `<style>`
/// element in the head apply to the root element, which comes before it.
pub struct StylesheetReader<'a>(pub &'a mut FlowConstructor);

impl Traversal<DomRef> for StylesheetReader<'_> {
    fn preorder_traverse(&mut self, node: DomRef) {
        self.0.read_stylesheet(&node);
    }

    fn postorder_traverse(&mut self, _node: DomRef) {}
}

impl Traversal<DomRef> for FlowConstructor {
    fn preorder_traverse(&mut self, node: DomRef) {
        if self.inside_replaced.is_some() {
            // the elements of an `<svg>` are drawn by the SVG code, not laid out, and the fallback
            // content of an element that shows its image is not shown
            return;
        }
        // the style of generated content was computed together with the one of its element
        let is_generated = node
            .clone()
            .into_element_ref()
            .is_some_and(|element| element.pseudo_element().is_some())
            || is_generated_image(&node);
        if !is_generated {
            self.compute_style(&node);
        }
        let mut footnote_call = None;
        if matches!(node.html_data, ParsedData::Element(_)) {
            if let Some(mut style) = NodeData::style(&node) {
                let footnote = !is_generated && self.can_place_footnote(&node, &style);
                if footnote {
                    style.blockify();
                    node.set_style(style.clone());
                }
                self.enter_counters(&node, &style, footnote);
                if is_generated {
                    self.fill_pseudo_element(&node, &style);
                } else {
                    self.generate_pseudo_elements(&node);
                    self.fill_word_break_opportunity(&node);
                    if footnote {
                        footnote_call = Some(self.prepare_footnote(&node, &style));
                    }
                }
            }
        }

        if crate::svg_dom::is_outermost_svg(&node) {
            if let Some(style) = NodeData::style(&node) {
                if style.box_.display != Display::None {
                    self.entity_constructor.pending_svg = self.svg_image(&node, &style);
                }
            }
            self.inside_replaced = Some(node.clone());
        }
        if let Some(mut style) = NodeData::style(&node)
            && !matches!(style.box_.display, Display::None | Display::Contents)
            && let ParsedData::Element(element) = &node.html_data
            && let Some(image) = self.entity_constructor.embedded_image(element)
        {
            if style.box_.display == Display::Inline {
                // an inline replaced element is placed on a line as a whole
                Arc::make_mut(&mut style.box_).display = Display::InlineBlock;
                node.set_style(style);
            }
            self.entity_constructor.pending_image = Some(image);
            self.inside_replaced = Some(node.clone());
        }
        let scoped = node.clone();
        self.entity_constructor.list_item_value = self.counters.value("list-item");
        if let Some(style) = NodeData::style(&scoped) {
            self.prepare_marker(&scoped, &style);
        }
        self.entity_constructor.build_entity(node);
        if let (Some(call), Some(LayoutEntity(body))) = (footnote_call, scoped.layout_entity()) {
            self.entity_constructor.world.write_storage::<components::FootnoteCall>()
                .insert(body, components::FootnoteCall(call)).unwrap();
        }
        self.entity_constructor.record_transform_scope(&scoped);
        self.record_vertical_align(&scoped);
    }

    fn postorder_traverse(&mut self, node: DomRef) {
        if let Some(svg) = &self.inside_replaced {
            if *svg != node {
                return;
            }
            self.inside_replaced = None;
        }
        if matches!(node.html_data, ParsedData::Element(_)) {
            self.counters.leave();
        }
        match node.html_data() {
            ParsedData::Element(_) => self.entity_constructor.build_formatting_context(&node),
            _ => {}
        }
        if self.footnote_whitespace.as_ref().is_some_and(|(body, _, _)| *body == node) {
            let (_, trim, in_word) = self.footnote_whitespace.take().unwrap();
            self.entity_constructor.interrupt_text(trim);
            self.entity_constructor.in_word = in_word;
        }
        // A table's columns do not generate boxes, so their widths are recorded here, where the
        // table's entity exists and its `<col>` children have their styles.
        let Some(LayoutEntity(entity)) = node.layout_entity() else { return };
        let is_table = NodeData::style(&node).is_some_and(|style| style.box_.display.is_table());
        if !is_table && !matches!(node.html_data(), ParsedData::Element(el) if el.name.local == local_name!("table")) {
            return;
        }
        let columns = table_columns(&node);
        if columns.columns.is_empty() {
            return;
        }
        let world = &self.entity_constructor.world;
        let table = if is_table {
            entity
        } else {
            // With e.g. `table { display: block }` the rows belong to an anonymous
            // table. Follow a row or row group to its box parent, not its DOM parent.
            let hierarchy = ecs_hierarchy::Hierarchy::fetch(world);
            let styles = world.read_storage::<ComputedValues>();
            let Some(wrapper) = TreeLinked::children(&node).find_map(|child| {
                let LayoutEntity(row) = child.layout_entity()?;
                let display = styles.get(row)?.box_.display;
                if !(display.is_table_row_group() || display == Display::TableRow) {
                    return None;
                }
                let parent = hierarchy.child(row)?.parent();
                styles.get(parent)?.box_.display.is_table().then_some(parent)
            }) else { return };
            wrapper
        };
        world.write_storage::<components::TableColumns>().insert(table, columns).unwrap();
    }
}

/// The declarations of the matched rules in the order of the cascade: the declarations of the
/// user agent, the presentational hints, the author's rules, the `style` attribute, then the
/// `!important` ones of the author and finally the ones of the user agent.
fn cascade_declarations<'a>(
    matched_rules: &[(bool, u32, &'a crate::style::parse::QualifiedRule)],
    hint: Option<&'a PropertyDeclarationBlock>,
    inline_style: Option<&'a PropertyDeclarationBlock>,
) -> Vec<&'a PropertyDeclaration<'a>> {
    let mut cascade = vec![];
    for (user_agent, _, rule) in matched_rules {
        if *user_agent {
            cascade.extend(rule.properties.normal_declarations());
        }
    }
    if let Some(block) = hint {
        cascade.extend(block.normal_declarations());
    }
    for (user_agent, _, rule) in matched_rules {
        if !*user_agent {
            cascade.extend(rule.properties.normal_declarations());
        }
    }
    // declarations in the `style` attribute override all matched rules
    if let Some(block) = inline_style {
        cascade.extend(block.normal_declarations());
    }
    for (user_agent, _, rule) in matched_rules {
        if !*user_agent {
            cascade.extend(rule.properties.important_declarations());
        }
    }
    if let Some(block) = inline_style {
        cascade.extend(block.important_declarations());
    }
    for (user_agent, _, rule) in matched_rules {
        if *user_agent {
            cascade.extend(rule.properties.important_declarations());
        }
    }
    cascade
}

/// The `colspan` and `rowspan` attributes of a table cell, if it has any.
/// https://html.spec.whatwg.org/multipage/tables.html#attributes-common-to-td-and-th-elements
fn table_cell_span(element_data: &ElementData) -> Option<components::TableCellSpan> {
    let attributes = element_data.attributes.borrow();
    let attribute = |name| {
        attributes
            .get(&QualName::new(None, ns!(), name))
            .and_then(|attr| attr.value.trim().parse::<u32>().ok())
    };
    let columns = attribute(local_name!("colspan"));
    let rows = attribute(local_name!("rowspan"));
    if columns.is_none() && rows.is_none() {
        return None;
    }
    Some(components::TableCellSpan {
        columns: columns.unwrap_or(1).clamp(1, 1000) as u16,
        rows: rows.unwrap_or(1).min(65534) as u16,
    })
}

/// The text a replaced element shows: the `value` of an `<input>`, or the state of a checkbox or
/// radio button. Only `<input>` is handled; a renderer without widgets has nothing else to show.
fn replaced_element_text<'a>(node: &'a impl AbstractNode<'a>) -> Option<String> {
    let ParsedData::Element(element_data) = node.html_data() else {
        return None;
    };
    if element_data.name != QualName::new(None, ns!(html), local_name!("input")) {
        return None;
    }

    let attributes = element_data.attributes.borrow();
    let has = |name| {
        attributes
            .get(&QualName::new(None, ns!(), name))
            .is_some()
    };
    let value = || {
        attributes
            .get(&QualName::new(None, ns!(), local_name!("value")))
            .map(|attribute| attribute.value.to_string())
    };
    let kind = attributes
        .get(&QualName::new(None, ns!(), local_name!("type")))
        .map(|attribute| attribute.value.to_ascii_lowercase())
        .unwrap_or_else(|| "text".into());

    Some(match kind.as_str() {
        // U+2610 and U+2611, the glyphs a font fallback is chosen for
        "checkbox" | "radio" => {
            if has(local_name!("checked")) {
                "\u{2611}".into()
            } else {
                "\u{2610}".into()
            }
        }
        _ => value().unwrap_or_default(),
    })
}

/// The `<col>` and `<colgroup>` children of a table, in column order.
/// https://html.spec.whatwg.org/multipage/tables.html#the-colgroup-element
fn table_columns(table: &DomRef) -> components::TableColumns {
    /// The `span` attribute, clamped to the range HTML allows.
    fn span(element_data: &ElementData) -> u16 {
        let attributes = element_data.attributes.borrow();
        attributes
            .get(&QualName::new(None, ns!(), local_name!("span")))
            .and_then(|attribute| attribute.value.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .clamp(1, 1000) as u16
    }

    fn collect(
        children: impl Iterator<Item = DomRef>,
        group: Option<(usize, Option<GenericSize>)>,
        tracks: &mut components::TableColumns,
    ) {
        for child in children {
            let Some(style) = NodeData::style(&child) else { continue };
            let display = style.box_.display;
            if !display.is_table_column() {
                continue;
            }
            let ParsedData::Element(element_data) = child.html_data() else { continue };
            let span = span(element_data);
            let width = match style.position.width {
                GenericSize::Auto => group.and_then(|(_, width)| width),
                width => Some(width),
            };
            if display == Display::TableColumnGroup {
                let group = tracks.groups.len();
                tracks.groups.push(style);
                let first = tracks.columns.len();
                collect(TreeLinked::children(&child), Some((group, width)), tracks);
                if tracks.columns.len() == first {
                    tracks.columns.push(components::TableColumn {
                        span,
                        width,
                        style: None,
                        group: Some(group),
                    });
                }
            } else {
                tracks.columns.push(components::TableColumn {
                    span,
                    width,
                    style: Some(style),
                    group: group.map(|(index, _)| index),
                });
            }
        }
    }

    let mut tracks = components::TableColumns::default();
    collect(TreeLinked::children(table), None, &mut tracks);
    tracks
}

pub trait AssignLayoutEntity {
    fn assign_layout_entity(&mut self, entity: LayoutEntity);
    fn layout_entity(&self) -> Option<LayoutEntity>;
}

impl AssignLayoutEntity for DomRef {
    fn assign_layout_entity(&mut self, entity: LayoutEntity) {
        self.layout_entity.set(Some(entity))
    }

    fn layout_entity(&self) -> Option<LayoutEntity> {
        self.layout_entity.get()
    }
}

pub trait Styled {
    fn style(&self) -> ComputedValues;
}

impl Styled for DomRef {
    fn style(&self) -> ComputedValues {
        NodeData::style(&self).expect("No style was assigned to DOM node.")
    }
}

pub trait HtmlNode: Sized {
    fn html_data(&self) -> &ParsedData;
}

impl HtmlNode for DomRef {
    fn html_data(&self) -> &ParsedData {
        &self.html_data
    }
}

pub trait IterChildren<'a>: Sized {
    type ChildrenIter: 'a + Iterator<Item = Self>;
    fn children(&'a self) -> Self::ChildrenIter;

    /// The children that the boxes of the node are made of: an element with `display: contents`
    /// has no box, so its own children are there in its place.
    fn layout_children(&'a self) -> Vec<Self>;

    fn next_sibling(&self) -> Option<Self>;
    fn previous_sibling(&self) -> Option<Self>;
    fn parent_node(&self) -> Option<Self>;
}

impl<'a> IterChildren<'a> for DomRef {
    type ChildrenIter = crate::tree::SiblingIter<DomRef>;
    fn children(&'a self) -> Self::ChildrenIter {
        TreeLinked::children(&self)
    }

    fn layout_children(&'a self) -> Vec<Self> {
        fn flatten(node: &DomRef, out: &mut Vec<DomRef>) {
            for child in TreeLinked::children(node) {
                let contents = matches!(child.html_data, ParsedData::Element(_))
                    && NodeData::style(&child).is_some_and(|style| style.box_.display == Display::Contents);
                if contents {
                    flatten(&child, out);
                } else {
                    out.push(child);
                }
            }
        }
        let mut out = vec![];
        flatten(self, &mut out);
        out
    }

    fn next_sibling(&self) -> Option<Self> {
        crate::tree::TreeLinked::next_sibling(&self)
    }

    fn previous_sibling(&self) -> Option<Self> {
        crate::tree::TreeLinked::previous_sibling(&self)
    }

    fn parent_node(&self) -> Option<Self> {
        crate::tree::TreeLinked::parent(&self)
    }
}

pub trait AbstractNode<'a>: AssignLayoutEntity + Styled + HtmlNode + IterChildren<'a> {}

impl<'a, T: 'a + AssignLayoutEntity + Styled + HtmlNode + IterChildren<'a>> AbstractNode<'a> for T {}

#[derive(PartialEq, Eq, Hash)]
struct FontSelector<Families> {
    families: Families,
    request: super::text::font_matching::FontRequest,
}

impl hashbrown::Equivalent<FontSelector<Vec<FontFamily>>> for FontSelector<&[FontFamily]> {
    fn equivalent(&self, key: &FontSelector<Vec<FontFamily>>) -> bool {
        self.families == key.families.as_slice() && self.request == key.request
    }
}

pub struct EntityConstructor {
    /// The value of the `list-item` counter of the element that is built.
    list_item_value: i64,
    /// What a `::marker` rule says about the marker of the list item that is built.
    marker: Option<MarkerOverride>,
    font_match_cache: hashbrown::HashMap<FontSelector<Vec<FontFamily>>, crate::layout::text::font::FontName, RandomState>,
    /// The fonts that the document can use, with its `@font-face` rules.
    fonts: Arc<super::text::font::FontContext>,
    /// The counter styles of the document, for the markers of list items.
    counter_styles: Arc<crate::style::counter_style::CounterStyles>,
    font_resolver: FontResolver,
    /// Whether the traversal is inside a `<math>` element.
    in_math: bool,
    pub world: World,
    trim_next_inline_whitespace: bool,
    /// The last character of the text in front of the next text node, without the white space
    /// behind it. `None` if there is something else than text.
    last_character: Option<char>,
    /// The white space at the end of that text: the run that ends in the space that is left of it,
    /// and whether it has a segment break, which may be removed (see `segment_break`). That
    /// depends on the text that follows.
    open_space: Option<(Entity, bool)>,
    /// Whether the text before the next text node ends inside of a word, for
    /// `text-transform: capitalize`.
    in_word: bool,
    /// The directory that the `src` of an `<img>` is relative to.
    base_dir: PathBuf,
    /// The images that were loaded, by `src`, so that an image that is used often is embedded
    /// once. `None` for an image that could not be loaded.
    images: HashMap<String, Option<Arc<crate::image::LoadedImage>>>,
    /// The image of the `<svg>` element that is built next.
    pending_svg: Option<crate::image::LoadedImage>,
    /// The image of the `<object>`, `<embed>` or `<video>` whose box is built next.
    pending_image: Option<components::ImageBox>,
    /// The text nodes of generated content that have references in them, with the references,
    /// until their text runs are built.
    reference_texts: Vec<(DomRef, Vec<super::references::ReferenceSpan>)>,
    /// The text runs of `reference_texts`.
    reference_runs: super::references::ReferenceRuns,
}

impl std::fmt::Debug for EntityConstructor {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("EntityConstructor").finish()
    }
}

/// The height of a line of text in `font` with `style` and the distance of its baseline from the
/// top: the line height, with the half-leading above and below the font's own height.
fn line_metrics(font: &Font, style: &ComputedValues) -> (Px, Px) {
    use super::text::font::FontUnit;
    let font_size = style.sizing.font_size;
    let ascent = font.scale_to_px(font.ascent(), font_size);
    let font_height = font.scale_to_px(font.font_height(), font_size);
    match style.sizing.line_height {
        LineHeight::Normal => {
            // Round each font metric directly to the whole-pixel value used by normal line height.
            let round = |units: FontUnit| Px((font_size.to_px_f64() * units.0 / 1000.0).round() as f32);
            let ascent = round(font.ascent());
            let gap = round(font.line_gap());
            (ascent - round(font.descent()) + gap, ascent + gap / 2)
        }
        LineHeight::LengthPercentage(lp) => {
            let line_height = lp.absolute(font_size);
            (line_height, ascent + (line_height - font_height) / 2)
        }
    }
}

impl EntityConstructor {
    pub fn new(mut world: World, base_dir: PathBuf) -> Self {
        world.register::<ComputedValues>();
        world.register::<InlineFormattingContext>();
        ecs_hierarchy::register(&mut world);
        world.register::<Position>();
        world.register::<components::TextRun>();
        world.register::<super::anchors::InlineAnchor>();
        world.register::<super::anchors::InlineSources>();
        world.register::<components::FootnoteCall>();
        world.register::<components::RelativeOffset>();
        world.register::<components::ElementAlign>();
        world.register::<components::StaticAnchor>();
        world.register::<components::LabelledControl>();
        world.register::<components::CanvasSize>();
        world.register::<components::VerticalAlignment>();
        world.register::<components::ListMarker>();
        world.register::<components::Decoration>();
        world.register::<MathNode>();
        world.register::<components::ImageBox>();
        world.register::<components::TableCellSpan>();
        world.register::<components::TableColumns>();
        world.insert(FontMap::new());
        world.insert(RootNode(None));
        world.insert(components::CanvasEntities::default());
        world.insert(components::TransformScopes::default());
        EntityConstructor {
            list_item_value: 0,
            marker: None,
            world,
            font_match_cache: Default::default(),
            fonts: super::text::font::FontContext::system(),
            counter_styles: Default::default(),
            font_resolver: Default::default(),
            in_math: false,
            trim_next_inline_whitespace: true,
            last_character: None,
            open_space: None,
            in_word: false,
            base_dir,
            images: Default::default(),
            pending_svg: None,
            pending_image: None,
            reference_texts: vec![],
            reference_runs: super::references::ReferenceRuns { runs: vec![], patchable: true, seen: vec![] },
        }
    }

    /// Uses the fonts of the document, which are made from its `@font-face` rules.
    pub fn set_fonts(&mut self, fonts: Arc<super::text::font::FontContext>) {
        self.font_resolver.set_fonts(fonts.clone());
        self.font_match_cache.clear();
        self.fonts = fonts;
    }

    /// Uses the counter styles of the document (its `@counter-style` rules).
    pub fn set_counter_styles(&mut self, styles: Arc<crate::style::counter_style::CounterStyles>) {
        self.counter_styles = styles;
    }

    /// Records the transform, the opacity and the clip of `overflow` of the node, if it has any, and
    /// that the node is inside of the transformed, translucent or clipping box that its parent is
    /// inside of.
    fn record_transform_scope(&mut self, node: &DomRef) {
        let Some(LayoutEntity(entity)) = node.layout_entity.get() else {
            return;
        };
        let Some(style) = NodeData::style(node) else {
            return;
        };
        // a transform of an inline box that is not replaced does nothing
        // (nor does an opacity: the colours of its text and decorations are made translucent
        // instead, where they are made)
        let not_inline = !matches!(style.box_.display, Display::Inline);
        let transformed = !style.effects.transform.0.is_empty() && not_inline;
        let translucent = style.box_.opacity < 1.0 && not_inline;
        let clip = overflow_clip(node, &style, not_inline);
        let mut scopes = self.world.write_resource::<components::TransformScopes>();
        let mut parent_scope = node
            .parent()
            .and_then(|parent| parent.layout_entity.get())
            .and_then(|LayoutEntity(parent)| scopes.scope.get(&parent).copied());
        // an absolutely positioned box is not cut off by the `overflow` of the boxes between it
        // and its containing block (the closest positioned or transformed ancestor; the page for a
        // `fixed` one, which is in no transformed box), only by the ones from the containing block outwards
        let scope_before_bypass = parent_scope;
        if style.box_.position.is_out_of_flow() {
            let fixed = style.box_.position == PositionSpec::Fixed;
            let mut between = vec![];
            let mut ancestor = node.parent();
            while let Some(current) = ancestor {
                let Some(entity) = current.layout_entity.get().map(|LayoutEntity(entity)| entity) else {
                    break;
                };
                let containing = !fixed
                    && NodeData::style(&current).is_some_and(|ancestor_style| {
                        ancestor_style.box_.position != PositionSpec::Static
                            || !ancestor_style.effects.transform.0.is_empty()
                    });
                if containing {
                    break;
                }
                between.push(entity);
                ancestor = current.parent();
            }
            while let Some(scope) = parent_scope {
                match scopes.boxes.get(&scope) {
                    Some(info) if info.is_clip_only() && between.contains(&scope) => parent_scope = info.parent,
                    _ => break,
                }
            }
        }
        if parent_scope != scope_before_bypass {
            scopes.escaped.insert(entity);
            scopes.scope.remove(&entity);
        }
        if transformed || translucent || clip.is_some() {
            scopes.boxes.insert(
                entity,
                components::TransformBox {
                    parent: parent_scope,
                    opacity: if translucent { style.box_.opacity } else { 1.0 },
                    transform: if transformed { style.effects.transform.clone() } else { Default::default() },
                    origin: style.effects.transform_origin,
                    font_size: crate::style::properties::computed::FontSizes::new(&style.font, &style.sizing),
                    clip,
                },
            );
            scopes.scope.insert(entity, entity);
        } else if let Some(scope) = parent_scope {
            scopes.scope.insert(entity, scope);
        }
    }

    /// Gives anonymous layout boxes the effect scope of their enclosing block.
    fn inherit_transform_scope(
        &self,
        container: Entity,
        hierarchy: &HierarchyMut,
        styles: &WriteStorage<ComputedValues>,
    ) {
        fn visit(
            entity: Entity,
            scope: Entity,
            hierarchy: &HierarchyMut,
            styles: &WriteStorage<ComputedValues>,
            scopes: &mut components::TransformScopes,
        ) {
            scopes.scope.entry(entity).or_insert(scope);
            for child in hierarchy.children(entity) {
                if styles.get(child).is_some_and(|style| style.box_.position.is_out_of_flow()) {
                    if !scopes.escaped.contains(&child) {
                        scopes.scope.entry(child).or_insert(scope);
                    }
                } else {
                    visit(child, scope, hierarchy, styles, scopes);
                }
            }
        }

        let mut scopes = self.world.write_resource::<components::TransformScopes>();
        if let Some(&scope) = scopes.scope.get(&container) {
            visit(container, scope, hierarchy, styles, &mut scopes);
        }
    }

    fn match_font(&mut self, style: &ComputedValues) -> Arc<Font> {
        let font_selector = FontSelector {
            families: style.font.font_family.as_slice(),
            request: self.fonts.request(style),
        };
        let mut font_map = self.world.write_resource::<FontMap>();
        let font_name = match self.font_match_cache.entry_ref(&font_selector) {
            EntryRef::Occupied(entry) => entry.into_mut(),
            EntryRef::Vacant(entry) => {
                let font = self.fonts.match_font(style);
                let name = register_font(&mut font_map, font).postscript_name();
                let owned_selector = FontSelector {
                    families: font_selector.families.to_vec(),
                    request: font_selector.request.clone(),
                };
                entry.insert_with_key(owned_selector, name)
            }
        };
        font_map[font_name].clone()
    }

    /// Like `match_font`, but prefers a font with an OpenType `MATH` table.
    fn match_math_font(&mut self, style: &ComputedValues) -> Arc<Font> {
        let font = self.fonts.match_math_font(style);
        let mut font_map = self.world.write_resource::<FontMap>();
        let name = register_font(&mut font_map, font).postscript_name();
        font_map[&name].clone()
    }

    /// The font and everything else that text with `style` is set in, with fallback fonts for the
    /// characters of `text`.
    fn text_face(&mut self, style: &ComputedValues, text: &str) -> (Arc<Font>, components::TextFace) {
        let font = self.match_font(style);
        let fallback = self.ensure_coverage(style, &font, text);
        let face = components::TextFace {
            font_name: font.postscript_name(),
            font_size: style.sizing.font_size,
            color: crate::style::properties::color::with_opacity(
                color_to_paint(style.appearance.color),
                style.appearance.paint_opacity(),
            ),
            fallback,
        };
        (font, face)
    }

    /// The tab stops of the text `node`, whose `tab-size` is `tab_size`: the spaces are those of the
    /// nearest block container around it, with its letter and word spacing.
    fn tab_stops<'a>(&mut self, node: &impl AbstractNode<'a>, tab_size: TabSize) -> components::TabStops {
        let mut block = node.parent_node();
        while let Some(parent) = block.as_ref().filter(|parent| matches!(parent.style().box_.display, Display::Inline | Display::Contents)) {
            block = parent.parent_node();
        }
        let style = block.map_or_else(|| node.style(), |block| block.style());
        let font_size = style.sizing.font_size;
        let (_, ch, _) = super::text::font::unit_metric_ratios(&style.font);
        let interval = match tab_size {
            TabSize::Length(length) => length,
            TabSize::Spaces(count) => {
                let (font, face) = self.text_face(&style, " ");
                let space: f64 = super::text::shape(" ", &font, &face.fallback, Some(0))
                    .iter()
                    .map(|(position, _)| position.x_advance.units().0)
                    .sum();
                Px::from_px((space / 1000.0) as f32 * font_size.to_px() * count).max(Px::ZERO)
            }
        };
        components::TabStops { interval, narrowest: Px::from_px(ch * font_size.to_px() / 2.0) }
    }

    /// The `text-autospace` of the elements around the text `node`, from its block container on, if it
    /// is not the same for all of them.
    fn autospace_ancestors<'a>(&mut self, node: &impl AbstractNode<'a>) -> Option<super::text::autospace::Ancestors> {
        let own = node.style();
        let is_same = |style: &ComputedValues| {
            style.text.text_autospace == own.text.text_autospace
                && style.text.text_autospace_size == own.text.text_autospace_size
                && style.sizing.font_size == own.sizing.font_size
                && Arc::ptr_eq(&style.font, &own.font)
        };
        let mut ancestors = Vec::new();
        let mut parent = node.parent_node();
        while let Some(element) = parent {
            let style = element.style();
            let is_block = !matches!(style.box_.display, Display::Inline | Display::Contents);
            ancestors.push((element.layout_entity().map(|LayoutEntity(entity)| entity), style));
            parent = if is_block { None } else { element.parent_node() };
        }
        if ancestors.iter().all(|(_, style)| is_same(style)) {
            return None;
        }
        Some(
            ancestors
                .iter()
                .rev()
                .map(|(entity, style)| {
                    let font = self.match_font(style);
                    (*entity, autospace(style, &font))
                })
                .collect(),
        )
    }

    /// Adds fallback fonts to `font` for the characters of `text` it has no glyph for.
    fn ensure_coverage(&mut self, style: &ComputedValues, font: &Font, text: &str) -> TextFonts {
        use crate::style::properties::specified::{TextOrientation, WritingMode};
        let mut font_map = self.world.write_resource::<FontMap>();
        let mut fonts = self
            .font_resolver
            .ensure_coverage(style, font, text, &mut font_map);
        // the spacing is in 1/1000 em, like the glyph advances
        let font_size = style.sizing.font_size.to_px();
        if font_size > 0.0 {
            fonts.letter_spacing = style.text.letter_spacing.absolute(style.sizing.font_size).to_px() / font_size * 1000.0;
            fonts.word_spacing = style.text.word_spacing.absolute(style.sizing.font_size).to_px() / font_size * 1000.0;
        }
        fonts.autospace = autospace(style, font);
        fonts.orientation = match style.text.writing_mode {
            WritingMode::HorizontalTb => None,
            WritingMode::VerticalRl | WritingMode::VerticalLr => Some(style.text.text_orientation),
            // (`text-orientation` has no effect in these)
            WritingMode::SidewaysRl | WritingMode::SidewaysLr => Some(TextOrientation::Sideways),
        };
        fonts
    }

    // Called on top-down traversal. Takes a node and its style to create a corresponding
    // `LayoutEntity`, and assigns the entity to the node.
    pub fn build_entity<'a>(&mut self, mut node: impl AbstractNode<'a>) {
        let style = node.style();

        // Columns do not generate boxes, and neither do elements with `display: contents`.
        if matches!(style.box_.display, Display::None | Display::Contents) || style.box_.display.is_table_column() {
            return;
        }

        let entity = match node.html_data() {
            ParsedData::Element(element_data) => {
                if element_data.name == QualName::new(None, ns!(mathml), local_name!("math")) {
                    self.in_math = true;
                }
                if element_data.name == QualName::new(None, ns!(html), local_name!("br")) {
                    // treat <br> as whitespace
                    self.interrupt_text(true);
                    self.in_word = false;
                }
                // the text in a box of its own does not continue a word of the text before it
                if style.box_.display != Display::Inline {
                    self.in_word = false;
                }

                let is_list_item = style.box_.display == Display::ListItem;
                // the number of the item is the value of its `list-item` counter, which counts
                // the items and follows `<ol start>` and `<li value>`
                let ordinal = if is_list_item {
                    self.list_item_value
                } else {
                    0
                };
                let marker_override = self.marker.take().filter(|_| is_list_item);
                let counter_styles = self.counter_styles.clone();
                let default_text = || style.appearance.list_style_type.marker_text(ordinal, &counter_styles).filter(|_| is_list_item);
                // an explicit text is the whole marker: it brings its own spacing
                let (marker_text, explicit) = match marker_override.as_ref().map(|marker| &marker.text) {
                    Some(MarkerText::Explicit(text)) => (Some(text.clone()), true),
                    Some(MarkerText::Hidden) => (None, false),
                    // a text as the `list-style-type` is the whole marker too
                    _ => (
                        default_text(),
                        matches!(style.appearance.list_style_type, crate::style::properties::specified::ListStyleType::String(_)),
                    ),
                };
                let marker = marker_text.filter(|text| !text.is_empty()).map(|text| {
                    let marker_style = marker_override.as_ref().map_or(&style, |marker| &marker.style);
                    let (_, face) = self.text_face(marker_style, &text);
                    let rtl = style.text.direction == crate::style::properties::specified::Direction::Rtl;
                    components::ListMarker { text, face, explicit, rtl, line: self.strut(marker_style), alone: None }
                });

                if style.box_.display.is_atomic_inline() || style.box_.display.is_block_level() {
                    // its contents are a block of their own, or start on a line of their own
                    self.interrupt_text(true);
                }
                let span = (style.box_.display == Display::TableCell)
                    .then(|| table_cell_span(element_data))
                    .flatten();
                let svg = self.pending_svg.take();
                let embedded = self.pending_image.take();
                // a `<canvas>` (and an `<iframe>`, whose document is not loaded) is a replaced box of 300 by 150 pixels, or the size of its
                // attributes, with nothing drawn in it (scripts do not run)
                let canvas = (element_data.name == QualName::new(None, ns!(html), local_name!("canvas"))
                    || element_data.name == QualName::new(None, ns!(html), local_name!("iframe")))
                .then(|| {
                    let dimension = |name, default: f32| {
                        element_data
                            .attributes
                            .borrow()
                            .get(&QualName::new(None, ns!(), name))
                            .and_then(|attribute| attribute.value.trim().parse::<f32>().ok())
                            .filter(|value| value.is_finite() && *value >= 0.0)
                            .unwrap_or(default)
                    };
                    (dimension(local_name!("width"), 300.0), dimension(local_name!("height"), 150.0))
                });
                // (one that cannot be drawn has a box, too, like an `<img>`)
                let is_image = canvas.is_some()
                    || element_data.name == QualName::new(None, ns!(svg), local_name!("svg"))
                    || embedded.is_some()
                    || element_data.name == QualName::new(None, ns!(html), local_name!("img"));
                let has = |wanted: &str| {
                    element_data
                        .attributes
                        .borrow()
                        .iter()
                        .any(|(name, _)| (*name.local).eq_ignore_ascii_case(wanted))
                };
                // an `<svg>` element with neither a `viewBox` nor both sizes has no ratio: the
                // side that has no length is 300 or 150 pixels, whatever the other one is
                let svg_ratioless = svg.is_some() && !has("viewBox") && !(has("width") && has("height"));
                let svg_size = svg.as_ref().map(|svg| svg.size());
                let image = match svg {
                    Some(svg) => {
                        let (width, height) = svg.size();
                        let ratio_only = has("viewBox")
                            && !has("width")
                            && !has("height")
                            && width > 0.0
                            && height > 0.0;
                        Some(components::ImageBox {
                            image: Arc::new(svg),
                            width,
                            height,
                            ratio_only,
                        })
                    }
                    None => embedded.or_else(|| is_image.then(|| self.image_of(element_data)).flatten()),
                };
                let mut style = style;
                if is_image && style.box_.display == Display::Inline {
                    // an inline replaced element is placed on a line as a whole
                    Arc::make_mut(&mut style.box_).display = Display::InlineBlock;
                }
                // an image is content: the white space after it is not at the start of the line
                if image.is_some() && style.box_.display == Display::InlineBlock {
                    self.interrupt_text(false);
                }
                let entity = self.build_default_entity(style);
                {
                    let mut canvas = self.world.write_resource::<components::CanvasEntities>();
                    if element_data.name == QualName::new(None, ns!(html), local_name!("html")) {
                        canvas.html.get_or_insert(entity.0);
                    } else if element_data.name == QualName::new(None, ns!(html), local_name!("body")) {
                        canvas.body.get_or_insert(entity.0);
                    }
                }
                if let Some(image) = image {
                    self.world
                        .write_storage::<components::ImageBox>()
                        .insert(entity.0, image)
                        .unwrap();
                }
                if let Some((width, height)) = canvas {
                    let ratioless = element_data.name == QualName::new(None, ns!(html), local_name!("iframe"));
                    self.world
                        .write_storage::<components::CanvasSize>()
                        .insert(entity.0, components::CanvasSize { width, height, ratioless })
                        .unwrap();
                }
                if let (true, Some((width, height)), None) = (svg_ratioless, svg_size, canvas) {
                    self.world
                        .write_storage::<components::CanvasSize>()
                        .insert(entity.0, components::CanvasSize { width, height, ratioless: true })
                        .unwrap();
                }
                if let Some(span) = span {
                    self.world
                        .write_storage::<components::TableCellSpan>()
                        .insert(entity.0, span)
                        .unwrap();
                }
                // (a replaced element has no markers)
                if let Some(marker) = marker.filter(|_| !is_image) {
                    let LayoutEntity(e) = entity;
                    self.world
                        .write_storage::<components::ListMarker>()
                        .insert(e, marker)
                        .unwrap();
                }
                entity
            }
            ParsedData::Document(_) => self.build_root_entity(),
            ParsedData::Text(string) => {
                // TODO: implement proper whitespace algorithm

                let mut text = string.borrow_mut();
                // the references in the text (of generated content), with the text before its white
                // space is processed
                let reference = self
                    .reference_texts
                    .iter()
                    .position(|(text_node, _)| {
                        matches!(&text_node.html_data, ParsedData::Text(cell) if std::ptr::eq(cell, string))
                    })
                    .map(|index| (self.reference_texts.swap_remove(index), text.clone()));
                // White space between the parts of a table has no box, also if it is preserved
                // (CSS 2.2, 17.2.1).
                if style.text.white_space.preserves_spaces()
                    && text.chars().all(|ch| ch.is_ascii_whitespace())
                    && node.parent_node().is_some_and(|parent| {
                        let display = parent.style().box_.display;
                        display.is_table_row_group()
                            || matches!(display, Display::Table | Display::InlineTable | Display::TableRow)
                    })
                {
                    return;
                }
                // (whether the text follows white space, which it then does not start with)
                let mut after_white_space = false;
                let mut segment_break_at_end = false;
                if style.text.white_space.preserves_spaces() {
                    if !text.starts_with(super::text::whitespace::is_whitespace) {
                        self.close_space(&text, &style.font.lang);
                    }
                    super::text::whitespace::process(&mut text, style.text.white_space, &Default::default());
                    // A preserved space does not collapse with a space next to it (CSS Text 3,
                    // phase 1), so the collapsible space at the start of the text behind this
                    // element stays, and it is removed only where a line starts there
                    // (`InlineView::line_pieces_with_anchors`).
                    if !text.is_empty() {
                        self.trim_next_inline_whitespace = false;
                    }
                } else {
                    match node.previous_sibling() {
                        // This block is replaced by an inline call in the surrounding text.
                        Some(previous) if previous.layout_entity().is_some_and(|LayoutEntity(entity)| {
                            self.world.read_storage::<components::FootnoteCall>().contains(entity)
                        }) => {}
                        Some(node)
                            if matches!(
                                node.style().box_.display,
                                Display::Inline
                                    | Display::Contents
                                    | Display::InlineBlock
                                    | Display::InlineTable
                                    | Display::InlineFlex
                                    | Display::InlineGrid
                            ) => {}
                        // Text at the start of an inline element continues the surrounding line.
                        None if node.parent_node().is_some_and(|parent| {
                            matches!(parent.style().box_.display, Display::Inline | Display::Contents)
                        }) => {}
                        _ => self.interrupt_text(true),
                    };

                    if style.text.white_space != crate::style::properties::specified::WhiteSpace::PreLine {
                        self.close_space(&text, &style.font.lang);
                        segment_break_at_end = text[text.trim_end_matches(super::text::whitespace::is_whitespace).len()..].contains('\n');
                    }
                    after_white_space = self.trim_next_inline_whitespace;
                    let context = super::text::whitespace::Context {
                        after_whitespace: after_white_space,
                        before: self.last_character,
                        lang: style.font.lang,
                    };
                    super::text::whitespace::process(&mut text, style.text.white_space, &context);

                    // A text node that collapsed away leaves the whitespace state unchanged.
                    if !text.is_empty() {
                        self.trim_next_inline_whitespace = text.ends_with([' ', '\n']);
                    }
                }
                if !text.is_empty() {
                    self.open_space = None;
                    // (preserved white space is a character like the others)
                    let visible = if style.text.white_space.preserves_spaces() { &**text } else { text.trim_end_matches(' ') };
                    self.last_character = super::text::whitespace::last_character(visible).or(self.last_character);
                }

                if text.is_empty() {
                    if reference.is_some() {
                        self.reference_runs.patchable = false;
                    }
                    return;
                } else {
                    let transformed = super::text::transform::apply(
                        &text,
                        style.text.text_transform,
                        &style.font.lang,
                        &mut self.in_word,
                    );
                    let background = inline_background(&node);
                    let edges = inline_box_edges(&node);
                    let leader = node.parent_node().and_then(|parent| leader_pattern(parent.html_data()));
                    let white_space = style.text.white_space;
                    let style_preserves = white_space.preserves_spaces() || white_space == crate::style::properties::specified::WhiteSpace::PreLine;
                    let tab_size = style.text.tab_size;
                    let transforms = style.text.text_transform != crate::style::properties::specified::TextTransform::None;
                    let built = self.build_text_entity(
                        style,
                        transformed.map_or(std::borrow::Cow::Borrowed(&**text), std::borrow::Cow::Owned),
                    );
                    if !style_preserves && text.ends_with(' ') {
                        self.open_space = Some((built.0, segment_break_at_end));
                    }
                    if let Some(((text_node, spans), raw)) = reference {
                        // (a text that the processing changed cannot be made again by putting other
                        // values in the places of the references)
                        if transforms || *text != raw || raw.contains('\u{00ad}') {
                            self.reference_runs.patchable = false;
                        } else {
                            self.reference_runs.runs.push(super::references::ReferenceRun {
                                run: built.0,
                                node: text_node,
                                text: raw,
                                spans,
                                white_space,
                                after_white_space,
                            });
                        }
                    }
                    if let Some(pattern) = leader {
                        if let Some(run) = self.world.write_storage::<components::TextRun>().get_mut(built.0) {
                            run.leader = Some(pattern.into());
                        }
                    }
                    if background.is_some() || edges.is_some() {
                        if let Some(run) = self.world.write_storage::<components::TextRun>().get_mut(built.0) {
                            run.background = background;
                            run.edges = edges;
                        }
                    }
                    let has_tabs = self.world.read_storage::<components::TextRun>().get(built.0).is_some_and(|run| run.text.contains('\t'));
                    if has_tabs {
                        let stops = self.tab_stops(&node, tab_size);
                        if let Some(run) = self.world.write_storage::<components::TextRun>().get_mut(built.0) {
                            run.tab_stops = Some(stops);
                        }
                    }
                    let autospace_ancestors = self.autospace_ancestors(&node);
                    if autospace_ancestors.is_some()
                        && let Some(run) = self.world.write_storage::<components::TextRun>().get_mut(built.0)
                    {
                        run.autospace_ancestors = autospace_ancestors;
                    }
                    // the outermost element around the text that does not wrap either
                    if !white_space.wraps() {
                        let region = node.parent_node().and_then(|parent| nowrap_region(&parent));
                        if let Some(run) = self.world.write_storage::<components::TextRun>().get_mut(built.0) {
                            run.nowrap_region = region;
                        }
                    }
                    built
                }
            }
            // comments and the like have no box
            ParsedData::Comment(_) | ParsedData::ProcessingInstruction(..) => return,
            _ => self.build_default_entity(style),
        };

        node.assign_layout_entity(entity);
    }

    // called on top-down traversal
    fn build_root_entity(&mut self) -> LayoutEntity {
        self.build_default_entity(Default::default())
    }

    // called on top-down traversal
    /// The image of an `<img>` element, with its intrinsic size. An image that cannot be loaded is
    /// logged and leaves an empty box.
    fn image_of(&mut self, element_data: &ElementData) -> Option<components::ImageBox> {
        let attribute = |name| {
            element_data
                .attributes
                .borrow()
                .get(&QualName::new(None, ns!(), name))
                .map(|attribute| attribute.value.to_string())
        };
        let Some(src) = attribute(local_name!("src")) else {
            if attribute(local_name!("srcset")).is_some() {
                log::warn!("an <img> has a `srcset` but no `src`: `srcset` is not supported, so no image is shown");
            } else {
                log::warn!("an <img> has no `src`: no image is shown");
            }
            return None;
        };
        self.load_image(&src, |error| log::error!("cannot load the image `{}`: {}", src, error))
    }

    /// The image that an `<object>`, an `<embed>` or the `poster` of a `<video>` shows. Without
    /// one, the element is an ordinary box: an `<object>` then shows its fallback content.
    fn embedded_image(&mut self, element_data: &ElementData) -> Option<components::ImageBox> {
        if element_data.name.ns != ns!(html) {
            return None;
        }
        let tag = &*element_data.name.local;
        let source = match tag {
            "object" => "data",
            "embed" => "src",
            "video" => "poster",
            _ => return None,
        };
        let src = crate::tagging::attribute(element_data, source).filter(|src| !src.trim().is_empty())?;
        if tag == "video" {
            return self.load_image(&src, |error| log::error!("cannot load the poster `{}`: {}", src, error));
        }
        let is_other_type = crate::tagging::attribute(element_data, "type").is_some_and(|kind| {
            let kind = kind.trim().to_ascii_lowercase();
            !kind.is_empty() && !kind.starts_with("image/")
        });
        if is_other_type {
            log::warn!("the content `{}` of an <{}> is not shown: only images are supported", src, tag);
            return None;
        }
        self.load_image(&src, |error| log::warn!("the content `{}` of an <{}> is not shown: {}", src, tag, error))
    }

    /// Loads an image, or takes it from the ones that were loaded before. `report` is called with
    /// the error the first time that it cannot be loaded.
    fn load_image(&mut self, src: &str, report: impl FnOnce(String)) -> Option<components::ImageBox> {
        let image = match self.images.get(src) {
            Some(image) => image.clone(),
            None => {
                let image = crate::image::load(src, &self.base_dir, &self.fonts).map(Arc::new).map_err(report).ok();
                self.images.insert(src.to_owned(), image.clone());
                image
            }
        }?;
        let (width, height) = image.size();
        Some(components::ImageBox {
            image,
            width,
            height,
            ratio_only: false,
        })
    }

    fn build_default_entity(&mut self, style: ComputedValues) -> LayoutEntity {
        self.world.create_entity().with(style).build().into()
    }

    /// The `vertical-align` of a box with its parent's font metrics (see
    /// [`components::AlignStep`]).
    fn align_step(
        &mut self,
        style: &ComputedValues,
        parent: &ComputedValues,
        atomic: bool,
    ) -> components::AlignStep {
        let font = self.match_font(style);
        let (line_height, baseline) = line_metrics(&font, style);
        let parent_font = self.match_font(parent);
        let parent_size = parent.sizing.font_size;
        components::AlignStep {
            align: style.box_.vertical_align,
            line_height,
            own: (!atomic).then_some((baseline, line_height - baseline)),
            parent_ascent: parent_font.scale_to_px(parent_font.ascent(), parent_size),
            parent_descent: Px(0.0) - parent_font.scale_to_px(parent_font.descent(), parent_size),
            parent_x_height: parent_font.x_height_px(parent_size),
            parent_font_size: parent_size,
        }
    }

    /// The ascent and descent of the strut of a block: a zero-width inline box with the block's
    /// font and line height. Line boxes start with it (CSS 2.1 §10.8.1), so a line without any
    /// inline content is still one line of the block's font tall.
    fn strut(&mut self, style: &ComputedValues) -> (Px, Px) {
        let font = self.match_font(style);
        let (line_height, baseline) = line_metrics(&font, style);
        (baseline, line_height - baseline)
    }

    /// `text` is moved into the run if it is owned and has no soft hyphens.
    /// Something that is not text is behind the text so far: whether white space that follows it is
    /// removed.
    fn interrupt_text(&mut self, trim: bool) {
        self.trim_next_inline_whitespace = trim;
        self.last_character = None;
        self.open_space = None;
    }

    /// Decides about the white space at the end of the text so far, when `text` follows it (with
    /// its white space): if it has a segment break that is removed there, the space goes.
    fn close_space(&mut self, text: &str, lang: &crate::style::properties::computed::Language) {
        use super::text::{segment_break, whitespace};
        let Some((run, segment_break)) = &mut self.open_space else { return };
        let following = text.trim_start_matches(whitespace::is_whitespace);
        *segment_break |= text[..text.len() - following.len()].contains('\n');
        if !*segment_break || !segment_break::is_removed(self.last_character, whitespace::first_character(following), lang) {
            return;
        }
        let run = *run;
        self.open_space = None;
        if let Some(text_run) = self.world.write_storage::<components::TextRun>().get_mut(run)
            && text_run.text.ends_with(' ')
        {
            text_run.text.pop();
            let end = text_run.text.len();
            text_run.manual_hyphen_points.retain(|&point| point <= end);
        }
    }

    fn build_text_entity<'t>(&mut self, style: ComputedValues, text: impl Into<std::borrow::Cow<'t, str>>) -> LayoutEntity {
        let text = text.into();
        // the soft hyphens are taken out of the text: they are where it may be hyphenated
        let mut manual_hyphen_points = Vec::new();
        let visible_text = if text.contains('\u{00ad}') {
            let mut visible_text = String::with_capacity(text.len());
            for character in text.chars() {
                if character == '\u{00ad}' {
                    manual_hyphen_points.push(visible_text.len());
                } else {
                    visible_text.push(character);
                }
            }
            visible_text
        } else {
            text.into_owned()
        };
        let (font, face) = self.text_face(&style, &visible_text);
        // a hyphen is inserted when a word is hyphenated
        if !font.covers('-') {
            let mut font_map = self.world.write_resource::<FontMap>();
            self.font_resolver.ensure_covered(&style, &font, "-", &mut font_map);
        }

        let (line_height, baseline) = line_metrics(&font, &style);

        let decoration = style.appearance.text_decoration;
        let decoration_style = components::DecorationStyle::of(&style, &font);
        let hyphens = style.text.hyphens;
        let hyphenate_limits = style.text.hyphenate_limit_chars.resolved();
        let hyphenate_character = style.text.hyphenate_character.text();
        let lang = style.font.lang.clone();
        let white_space = style.text.white_space;
        let entity = self
            .world
            .create_entity()
            .with(style)
            .with(components::TextRun {
                face,
                text: visible_text,
                line_height,
                baseline,
                decoration,
                decoration_style,
                background: None,
                edges: None,
                inline_edge: None,
                bidi_control: false,
                hyphens,
                manual_hyphen_points,
                lang,
                leader: None,
                tab_stops: None,
                hyphenate_limits: hyphenate_limits,
                hyphenate_character,
                nowrap_region: None,
                autospace_ancestors: None,
                glyphs: Default::default(),
                white_space,
            })
            .build();
        LayoutEntity(entity)
    }

    // Called on bottom-up traversal. Traverses the node's children and decides (based on their
    // computed styles) whether to build a block formatting context or an inline formatting
    // context.
    pub fn build_formatting_context<'a, Node: AbstractNode<'a>>(&mut self, node: &'a Node) {
        if node.layout_entity().is_none() {
            return;
        }

        if self.in_math {
            self.build_math_node(node);
            return;
        }

        // An image has no content: it stays a leaf box, which is as big as the image.
        if let LayoutEntity(entity) = node.layout_entity().unwrap()
            && (self.world.read_storage::<components::ImageBox>().contains(entity)
                || self.world.read_storage::<components::CanvasSize>().contains(entity))
        {
            return;
        }

        if node.style().box_.display.is_atomic_inline() {
            // an inline-block box is content, so the whitespace after it must be kept
            self.interrupt_text(false);
        }
        // what follows a block-level box starts a new line, where white space is removed
        if node.style().box_.display.is_block_level() && !node.style().box_.display.is_atomic_inline() {
            self.interrupt_text(true);
        }

        let is_display_inline = |node: &Node| match node.style().box_.display {
            Display::Inline => true,
            _ => false,
        };

        if is_display_inline(node) {
            self.build_inline_formatting_context(node)
        } else {
            self.build_block_formatting_context(node);
            let LayoutEntity(entity) = node.layout_entity().unwrap();
            self.make_room_for_marker(entity);
        }
    }

    /// The marker of a list item is beside its first line. If there is none (the item is empty, or has nothing but an image),
    /// the marker is at the top of the item, and the item is at least as high as the line of the marker.
    fn make_room_for_marker(&mut self, item: Entity) {
        let mut markers = self.world.write_storage::<components::ListMarker>();
        if !markers.contains(item) {
            return;
        }
        let mut styles = self.world.write_storage::<ComputedValues>();
        let Some(style) = styles.get(item) else { return };
        let flow = Flow::from(style.text.writing_mode);
        if self.has_line_in(item, flow, &markers, &styles) {
            return;
        }
        let marker = markers.get_mut(item).unwrap();
        marker.alone = Some(flow);

        let mut style = style.clone();
        let of_edges = style.box_.box_sizing == crate::style::properties::specified::BoxSizing::BorderBox;
        let position = Arc::make_mut(&mut style.position);
        let vertical = flow.is_vertical();
        let edges = if vertical {
            let paddings = [position.padding_left, position.padding_right];
            (paddings, position.used_border_left_width() + position.used_border_right_width())
        } else {
            let paddings = [position.padding_top, position.padding_bottom];
            (paddings, position.used_border_top_width() + position.used_border_bottom_width())
        };
        let mut least = marker.line.0 + marker.line.1;
        if of_edges {
            least += edges.1;
            for padding in edges.0 {
                least += padding.length_percentage().without_percentages();
            }
        }
        let (size, min, max) = if vertical {
            (position.width, &mut position.min_width, position.max_width)
        } else {
            (position.height, &mut position.min_height, position.max_height)
        };
        let px = |size| match size {
            GenericSize::LengthPercentage(LengthPercentage::PixelLength(size)) => Some(size),
            _ => None,
        };
        // (an item that has a height keeps it)
        if size == GenericSize::Auto && (min.fits_content() || px(*min).is_some_and(|min| min < least)) {
            *min = GenericSize::LengthPercentage(px(max).map_or(least, |max| max.min(least)).into());
            styles.insert(item, style).unwrap();
        }
    }

    /// Whether there is a line in a box that the marker of a list item around it can be beside, or a marker without a line. The
    /// lines in floats and absolutely positioned boxes do not count, nor do the ones that run in another direction.
    fn has_line_in(
        &self,
        item: Entity,
        flow: Flow,
        markers: &WriteStorage<components::ListMarker>,
        styles: &WriteStorage<ComputedValues>,
    ) -> bool {
        let hierarchy = HierarchyMut::fetch(&self.world);
        let paragraphs = self.world.read_storage::<InlineFormattingContext>();
        let text_runs = self.world.read_storage::<components::TextRun>();
        let is_beside = |style: &ComputedValues| {
            !style.box_.position.is_out_of_flow()
                && style.page.float == crate::style::properties::specified::Float::None
                && Flow::from(style.text.writing_mode).is_vertical() == flow.is_vertical()
        };
        let mut pending = vec![item];
        while let Some(entity) = pending.pop() {
            // (a line with nothing but empty inline boxes is not there, CSS 2.1, 9.4.2)
            if paragraphs.get(entity).is_some_and(|paragraph| Self::has_line(&paragraph.elements, &text_runs, styles))
                || markers.get(entity).is_some_and(|marker| marker.alone.is_some())
            {
                return true;
            }
            pending.extend(hierarchy.children(entity).filter(|&child| styles.get(child).is_none_or(is_beside)));
        }
        false
    }

    /// Whether the next box in the block container `parent` follows one that is in the flow (the
    /// text of a flex or grid container is an item of its own).
    fn is_continued(parent: Entity, style: &ComputedValues, hierarchy: &HierarchyMut, computed_values: &WriteStorage<ComputedValues>) -> bool {
        use crate::style::properties::specified::Float;
        !style.box_.display.is_flex_or_grid()
            && hierarchy.children(parent).any(|child| {
                computed_values.get(child).is_none_or(|style| {
                    !style.box_.position.is_out_of_flow() && style.page.float == Float::None
                })
            })
    }

    fn build_anonymous_block(
        entities: &Entities,
        inline_formatting_contexts: &mut WriteStorage<InlineFormattingContext>,
        computed_values: &mut WriteStorage<ComputedValues>,
        elements: &[Entity],
        style: &ComputedValues,
        strut: (Px, Px),
        continued: bool,
    ) -> Entity {
        let mut context = InlineFormattingContext::new(elements.to_owned(), style, strut);
        context.continued = continued;
        // build anonymous block element
        entities
            .build_entity()
            .with(
                context,
                inline_formatting_contexts,
            )
            .with(style.anonymous_block(), computed_values)
            .build()
    }

    /// Whether inline content has a line: it does, unless it is only the struts of empty inline boxes (with the controls of
    /// their `unicode-bidi`), which CSS treats as not existing. The margins, borders and paddings at the ends of a box are runs
    /// with a character, and count. A `<br>` is an empty run, but its forced break ends a line, so it counts, too.
    /// <https://drafts.csswg.org/css-inline-3/#invisible-line-boxes>
    fn has_line(
        elements: &[Entity],
        text_runs: &specs::ReadStorage<components::TextRun>,
        computed_values: &WriteStorage<ComputedValues>,
    ) -> bool {
        elements.iter().any(|entity| {
            // (the soft hyphens are not in the text)
            let is_empty = |run: &components::TextRun| run.bidi_control || run.text.is_empty() && run.manual_hyphen_points.is_empty();
            text_runs.get(*entity).is_none_or(|run| !is_empty(run))
                || computed_values
                    .get(*entity)
                    .is_some_and(|style| style.box_.line_break == LineBreak::Force)
        })
    }

    /// How many of the elements are up to the last forced line break, if there is nothing but
    /// spaces and empty inline boxes behind it: what comes next is at the start of a line.
    fn end_of_broken_line(
        elements: &[Entity],
        text_runs: &specs::ReadStorage<components::TextRun>,
        computed_values: &WriteStorage<ComputedValues>,
    ) -> Option<usize> {
        for (index, &entity) in elements.iter().enumerate().rev() {
            let style = computed_values.get(entity);
            if style.is_some_and(|style| style.box_.line_break == LineBreak::Force) {
                return Some(index + 1);
            }
            let is_blank = text_runs.get(entity).is_some_and(|run| run.text.chars().all(|c| c == ' '))
                && style.is_none_or(|style| !style.text.white_space.preserves_spaces());
            if !is_blank {
                return None;
            }
        }
        None
    }

    /// Puts the first `count` inline-level elements in an anonymous block at the end of `parent`,
    /// with the absolutely positioned boxes that are anchored in them.
    fn end_anonymous_block(
        count: usize,
        inline_level_elements: &mut Vec<Entity>,
        parent: Entity,
        style: &ComputedValues,
        strut: (Px, Px),
        entities: &Entities,
        computed_values: &mut WriteStorage<ComputedValues>,
        inline_formatting_contexts: &mut WriteStorage<InlineFormattingContext>,
        hierarchy: &mut HierarchyMut,
        static_anchors: &WriteStorage<components::StaticAnchor>,
        anchored: &mut Vec<Entity>,
    ) {
        let elements: Vec<Entity> = inline_level_elements.drain(..count).collect();
        let continued = Self::is_continued(parent, style, hierarchy, computed_values);
        let anonymous = Self::build_anonymous_block(
            entities,
            inline_formatting_contexts,
            computed_values,
            &elements,
            style,
            strut,
            continued,
        );
        hierarchy.append_child(parent, anonymous);
        anchored.retain(|&child| {
            let stays = static_anchors.get(child).is_some_and(|anchor| inline_level_elements.contains(&anchor.0));
            if !stays {
                hierarchy.append_child(anonymous, child);
            }
            stays
        });
    }

    fn build_blocks(
        elem_iter: impl Iterator<Item = Entity>,
        inline_level_elements: &mut Vec<Entity>,
        parent: Entity,
        style: &ComputedValues,
        strut: (Px, Px),
        entities: &Entities,
        computed_values: &mut WriteStorage<ComputedValues>,
        inline_formatting_contexts: &mut WriteStorage<InlineFormattingContext>,
        hierarchy: &mut HierarchyMut,
        // (`None` for the content of an inline box: it got its shifts when that box was built)
        mut shifts: Option<&mut InlineShifts>,
        math_nodes: &specs::ReadStorage<MathNode>,
        text_runs: &specs::ReadStorage<components::TextRun>,
        static_anchors: &mut WriteStorage<components::StaticAnchor>,
        anchored: &mut Vec<Entity>,
    ) {
        // The inline content of a block container can be split behind a `<br>`. (An inline box is
        // split when the block container around it is built, and the text of a flex or grid
        // container is one item.)
        let container = computed_values
            .get(parent)
            .filter(|style| style.box_.display != Display::Inline && !style.box_.display.is_flex_or_grid())
            .cloned();
        for elem in elem_iter {
            let child_style = computed_values.get(elem);
            let display = child_style
                .map(|s| s.box_.display)
                .unwrap_or(Display::Inline);
            let position = child_style.map(|s| s.box_.position).unwrap_or_default();

            // The static position of a box behind inline content is at the line that the content
            // ends on: the box goes with the paragraph and does not split it. (The one of a child
            // of a flex or grid container does not depend on the other children.)
            if position.is_out_of_flow() {
                if Self::has_line(inline_level_elements, text_runs, computed_values)
                    && !style.box_.display.is_flex_or_grid()
                    && let Some(&after) = inline_level_elements.last()
                {
                    static_anchors.insert(elem, components::StaticAnchor(after)).unwrap();
                    anchored.push(elem);
                } else {
                    hierarchy.append_child(parent, elem);
                }
                continue;
            }

            // A float beside the text is placed at the top of the line that it is on, which the
            // layout approximates with the top of the paragraph: the float goes in front of the
            // anonymous block that holds the inline content around it, and does not split that
            // content into two paragraphs.
            // (a float that was block-level is between blocks: it splits the text before it from
            // the text after it, unless there is no text before it)
            if child_style.is_some_and(|style| {
                matches!(
                    style.page.float,
                    crate::style::properties::specified::Float::Left | crate::style::properties::specified::Float::Right
                ) && (style.box_.was_inline_level || !Self::has_line(inline_level_elements, text_runs, computed_values))
            }) {
                // (behind a `<br>` it is at the top of the line that starts there)
                if child_style.is_some_and(|style| style.box_.was_inline_level)
                    && let Some(container) = &container
                    && let Some(count) = Self::end_of_broken_line(inline_level_elements, text_runs, computed_values)
                {
                    Self::end_anonymous_block(
                        count,
                        inline_level_elements,
                        parent,
                        container,
                        strut,
                        entities,
                        computed_values,
                        inline_formatting_contexts,
                        hierarchy,
                        static_anchors,
                        anchored,
                    );
                }
                hierarchy.append_child(parent, elem);
                continue;
            }

            if display.is_atomic_inline() {
                // an atomic inline-level box: its contents stay in its own formatting context
                if let (Some(style), Some(shifts)) = (child_style, shifts.as_deref_mut()) {
                    shifts.apply(elem, &[elem], style);
                }
                inline_level_elements.push(elem);
                continue;
            }

            if display.is_block_level() {
                if !Self::has_line(inline_level_elements, text_runs, computed_values) {
                    inline_level_elements.clear();
                }
                if !inline_level_elements.is_empty() {
                    Self::end_anonymous_block(
                        inline_level_elements.len(),
                        inline_level_elements,
                        parent,
                        style,
                        strut,
                        entities,
                        computed_values,
                        inline_formatting_contexts,
                        hierarchy,
                        static_anchors,
                        anchored,
                    );
                }
                hierarchy.append_child(parent, elem);
            } else {
                if let Some(InlineFormattingContext { elements, .. }) = inline_formatting_contexts.remove(elem)
                {
                    if let (Some(style), Some(shifts)) = (child_style, shifts.as_deref_mut()) {
                        shifts.apply(elem, &elements, style);
                    }
                    Self::build_blocks(
                        elements.into_iter(),
                        inline_level_elements,
                        parent,
                        style,
                        strut,
                        entities,
                        computed_values,
                        inline_formatting_contexts,
                        hierarchy,
                        None,
                        math_nodes,
                        text_runs,
                        static_anchors,
                        anchored,
                    );
                } else {
                    // a formula is placed on the line as a whole, like an `inline-block`
                    if let (Some(style), Some(shifts)) = (child_style, shifts.as_deref_mut())
                        && math_nodes.contains(elem)
                    {
                        shifts.apply(elem, &[elem], style);
                    }
                    let clear = child_style
                        .filter(|style| style.box_.line_break == LineBreak::Force)
                        .map_or(Clear::None, |style| style.page.clear);
                    inline_level_elements.push(elem);
                    // `clear` of a `<br>`: what is behind the line that it ends is below the
                    // floats, like behind an empty block with this `clear`
                    if clear != Clear::None
                        && let Some(container) = &container
                    {
                        Self::end_anonymous_block(
                            inline_level_elements.len(),
                            inline_level_elements,
                            parent,
                            container,
                            strut,
                            entities,
                            computed_values,
                            inline_formatting_contexts,
                            hierarchy,
                            static_anchors,
                            anchored,
                        );
                        let mut style = container.anonymous_block();
                        Arc::make_mut(&mut style.page).clear = clear;
                        let cleared = entities
                            .build_entity()
                            .with(InlineFormattingContext::new(vec![], container, strut), inline_formatting_contexts)
                            .with(style, computed_values)
                            .build();
                        hierarchy.append_child(parent, cleared);
                    }
                }
            }
        }
    }

    fn is_table_internal(computed_values: &WriteStorage<ComputedValues>, entity: Entity) -> bool {
        computed_values.get(entity).is_some_and(|style| {
            let display = style.box_.display;
            display.is_table_row_group()
                || matches!(display, Display::TableRow | Display::TableCell | Display::TableCaption)
        })
    }

    /// Wraps consecutive siblings that need an anonymous table, an anonymous cell (inside of a
    /// table, a row group or a row) or an anonymous row (cells inside of a table or a row group).
    /// An out-of-flow sibling stays in the current wrapper if one is open.
    fn wrap_table_children(
        parent: Entity,
        wrapper_display: Display,
        hierarchy: &mut HierarchyMut,
        entities: &Entities,
        computed_values: &mut WriteStorage<ComputedValues>,
        style: &ComputedValues,
    ) {
        let mut wrapper = None;
        let mut wrappers = vec![];
        let mut next = hierarchy.parent(parent).and_then(Parent::first_child);
        while let Some(child) = next {
            next = hierarchy.child(child).and_then(Child::next_sibling);
            let absolute = computed_values.get(child)
                .is_some_and(|style| style.box_.position.is_out_of_flow());
            if !absolute {
                let needs_wrapper = match wrapper_display {
                    Display::TableRow => computed_values.get(child).is_some_and(|style| style.box_.display == Display::TableCell),
                    Display::TableCell => !Self::is_table_internal(computed_values, child),
                    _ => Self::is_table_internal(computed_values, child),
                };
                if !needs_wrapper {
                    wrapper = None;
                    continue;
                }
                if wrapper.is_none() {
                    let mut wrapper_style = style.anonymous_block();
                    let box_style = Arc::make_mut(&mut wrapper_style.box_);
                    box_style.display = wrapper_display;
                    box_style.anonymous_table_cell = wrapper_display == Display::TableCell;
                    let entity = entities.build_entity().with(wrapper_style, computed_values).build();
                    hierarchy.insert_before(child, entity);
                    wrapper = Some(entity);
                    wrappers.push(entity);
                }
            }
            if let Some(wrapper) = wrapper {
                hierarchy.detach(child);
                hierarchy.append_child(wrapper, child);
            }
        }
        // (the cells in an anonymous table)
        if wrapper_display == Display::Table {
            for wrapper in wrappers {
                Self::wrap_table_children(wrapper, Display::TableRow, hierarchy, entities, computed_values, style);
            }
        }
    }

    /// Gives the columns of a multi-column container with spanners (`column-span: all`) to
    /// anonymous boxes around the runs of its other kids, the rows of columns: the container
    /// becomes a block of the rows and the spanners, which starts a formatting context of its own
    /// (the margins of its kids do not collapse with its own). Every row is a container with
    /// columns that is balanced on its own, and is split over pages like any other, and a spanner
    /// is a block like any other, which is split over pages, too.
    ///
    /// A spanner deeper in the content, in blocks that it cuts, is made a kid first: the blocks
    /// around it are cut in parts (see [`Self::cut_around_spanners`]).
    ///
    /// Only a container whose height is the one of its content: the spanners of a container with
    /// a height are laid out with the container (see `taffy_layout::columns`), which is not
    /// split over pages.
    /// https://www.w3.org/TR/css-multicol-1/#column-span
    fn wrap_column_rows(
        parent: Entity,
        style: &ComputedValues,
        hierarchy: &mut HierarchyMut,
        entities: &Entities,
        computed_values: &mut WriteStorage<ComputedValues>,
    ) {
        use crate::style::properties::computed::ColumnWidth;
        use crate::style::properties::specified::ColumnCount;
        let layout = &style.layout;
        let multicol = (layout.column_count != ColumnCount::Auto || layout.column_width != ColumnWidth::Auto)
            && matches!(style.box_.display, Display::Block | Display::ListItem | Display::InlineBlock)
            && spanning::horizontal(style);
        if !multicol || !spanning::content_height(style) {
            return;
        }
        if !spanning::contains_spanner(parent, hierarchy, computed_values) {
            return;
        }
        // the spanners in boxes of the container become its kids, between the parts of the boxes
        let kids: Vec<Entity> = hierarchy.children(parent).collect();
        for kid in kids {
            if !spanning::is_spanner_in(kid, computed_values) && spanning::cut(kid, hierarchy, computed_values) {
                let pieces = Self::cut_around_spanners(kid, hierarchy, entities, computed_values);
                let mut behind = kid;
                for piece in pieces.into_iter().skip(1) {
                    match hierarchy.child(behind).and_then(Child::next_sibling) {
                        Some(next) => hierarchy.insert_before(next, piece),
                        None => hierarchy.append_child(parent, piece),
                    }
                    behind = piece;
                }
            }
        }
        // the rows have the columns of the container, and nothing else of it but what they inherit
        let mut row_style = style.anonymous_block();
        {
            let row = std::sync::Arc::make_mut(&mut row_style.layout);
            row.column_count = layout.column_count;
            row.column_width = layout.column_width;
            row.column_gap = layout.column_gap;
            row.column_fill = layout.column_fill;
            row.column_rule_width = layout.column_rule_width;
            row.column_rule_style = layout.column_rule_style;
            row.column_rule_color = layout.column_rule_color;
        }
        let mut row: Option<Entity> = None;
        for kid in hierarchy.children(parent).collect::<Vec<_>>() {
            if spanning::is_spanner_in(kid, computed_values) {
                row = None;
                continue;
            }
            let absolute = computed_values.get(kid).is_some_and(spanning::out_of_flow);
            // (a box out of the flow stays where it is if no row is open)
            if row.is_none() && !absolute {
                let entity = entities.build_entity().with(row_style.clone(), computed_values).build();
                hierarchy.insert_before(kid, entity);
                row = Some(entity);
            }
            if let Some(row) = row {
                hierarchy.detach(kid);
                hierarchy.append_child(row, kid);
            }
        }
        let mut container = style.clone();
        {
            let layout = std::sync::Arc::make_mut(&mut container.layout);
            layout.column_count = ColumnCount::Auto;
            layout.column_width = ColumnWidth::Auto;
        }
        std::sync::Arc::make_mut(&mut container.box_).columns_in_rows = true;
        computed_values.insert(parent, container).unwrap();
    }

    /// Cuts a block with spanners in it around them: the block keeps its kids in front of the
    /// first spanner, and every run of kids behind a spanner goes into a part of the block, an
    /// anonymous box with its style. Returns the block, the spanners and the parts, in order; the
    /// block stays where it is, the others are not in the tree. A block in it with a spanner is
    /// cut first, so that the spanners come out of all of them.
    ///
    /// The parts are the fragments of the block that the specification has (a block is split
    /// around a spanner, with an empty part in front of it if it is the first kid, and behind it
    /// if it is the last): the edges and margins are where the block starts and ends, at the top
    /// of the first part and the bottom of the last, and so are the breaks before and after it.
    /// The other parts have none of what a box has once (the marker of a list item, counters,
    /// bookmarks, strings).
    fn cut_around_spanners(
        block: Entity,
        hierarchy: &mut HierarchyMut,
        entities: &Entities,
        computed_values: &mut WriteStorage<ComputedValues>,
    ) -> Vec<Entity> {
        let style = computed_values.get(block).expect("a block has a style").clone();
        let mut out = vec![block];
        let mut parts = vec![block];
        // the part that the kids go into: none behind a spanner, until a kid comes
        let mut part = Some(block);
        for kid in hierarchy.children(block).collect::<Vec<_>>() {
            let pieces = if !spanning::is_spanner_in(kid, computed_values) && spanning::cut(kid, hierarchy, computed_values) {
                Self::cut_around_spanners(kid, hierarchy, entities, computed_values)
            } else {
                vec![kid]
            };
            for piece in pieces {
                if spanning::is_spanner_in(piece, computed_values) {
                    if hierarchy.child(piece).is_some() {
                        hierarchy.detach(piece);
                    }
                    out.push(piece);
                    part = None;
                    continue;
                }
                let into = *part.get_or_insert_with(|| {
                    let entity = entities.build_entity().with(style.clone(), computed_values).build();
                    out.push(entity);
                    parts.push(entity);
                    entity
                });
                if hierarchy.child(piece).map(|links| links.parent()) != Some(into) {
                    if hierarchy.child(piece).is_some() {
                        hierarchy.detach(piece);
                    }
                    hierarchy.append_child(into, piece);
                }
            }
        }
        // (behind a spanner that is the last kid, the block has an empty part with its bottom)
        if part.is_none() {
            let entity = entities.build_entity().with(style.clone(), computed_values).build();
            out.push(entity);
            parts.push(entity);
        }
        let count = parts.len();
        for (index, &entity) in parts.iter().enumerate() {
            let part = spanning::part_style(&style, index == 0, index + 1 == count);
            computed_values.insert(entity, part).unwrap();
        }
        out
    }

    // called on bottom-up traversal
    fn build_block_formatting_context<'a>(&mut self, node: &'a impl AbstractNode<'a>) {
        // An `<input>` has no children: the text it shows comes from its attributes. It has to be
        // built before the storages below borrow the world.
        let replaced_text = replaced_element_text(node)
            .filter(|_| node.children().next().is_none())
            .map(|text| self.build_text_entity(node.style(), text).0);
        // The strut is computed from the block's font, which needs the font map: like the text
        // above, it has to be built before the storages below borrow the world.
        let strut = self.strut(&node.style());

        let entities = self.world.entities();
        let mut hierarchy = HierarchyMut::fetch(&self.world);
        let mut inline_formatting_contexts = self.world.write_storage::<InlineFormattingContext>();
        let mut computed_values = self.world.write_storage::<ComputedValues>();
        let mut shifts = InlineShifts::fetch(&self.world);
        let math_nodes = self.world.read_storage::<MathNode>();
        let text_runs = self.world.read_storage::<components::TextRun>();

        let LayoutEntity(entity) = node.layout_entity().unwrap();
        if let ParsedData::Element(element) = node.html_data() {
            if element.name.ns == ns!(html) && matches!(&*element.name.local, "input" | "button") {
                let mut controls = self.world.write_storage::<components::LabelledControl>();
                controls.insert(entity, components::LabelledControl).unwrap();
            }
        }

        let style = computed_values.get(entity).unwrap().clone();

        let mut static_anchors = self.world.write_storage::<components::StaticAnchor>();

        let mut inline_level_elements = vec![];
        // the absolutely positioned boxes in the inline content that is not in a block yet
        let mut anchored = vec![];

        let footnote_calls = self.world.read_storage::<components::FootnoteCall>();
        let entity_iter = node
            .layout_children()
            .into_iter()
            .filter_map(|child| {
                let LayoutEntity(entity) = child.layout_entity()?;
                Some(footnote_calls.get(entity).map_or(entity, |call| call.0))
            });

        Self::build_blocks(
            entity_iter,
            &mut inline_level_elements,
            entity,
            &style,
            strut,
            &entities,
            &mut computed_values,
            &mut inline_formatting_contexts,
            &mut hierarchy,
            Some(&mut shifts),
            &math_nodes,
            &text_runs,
            &mut static_anchors,
            &mut anchored,
        );

        // (a block with nothing but empty inline boxes in it is like one with nothing in it)
        if !Self::has_line(&inline_level_elements, &text_runs, &computed_values) {
            inline_level_elements.clear();
        }

        let has_block_level_elements = hierarchy.children(entity).any(|child| {
            computed_values.get(child).is_none_or(|style| !style.box_.position.is_out_of_flow())
        });
        // A flex or grid container without content in the flow (only out-of-flow children, or
        // none) is still a container: its tracks give it a size and its out-of-flow children are
        // placed in them.
        let is_empty_container = style.box_.display.is_flex_or_grid()
            && inline_level_elements.is_empty()
            && replaced_text.is_none();
        // The text of a flex or grid container is in an anonymous item of it, which is aligned
        // like any other item: the container does not lay it out as a block of its own (unless it
        // is the text of a replaced element, like the value of an `input`).
        let has_anonymous_item = style.box_.display.is_flex_or_grid()
            && !inline_level_elements.is_empty()
            && replaced_text.is_none();
        if !has_block_level_elements && !is_empty_container && !has_anonymous_item {
            // no block-level elements were found, so we create a inline_formatting_context
            for child in anchored {
                hierarchy.append_child(entity, child);
            }
            if inline_level_elements.is_empty()
                && let Some(text) = replaced_text
            {
                inline_level_elements.push(text);
            }
            inline_formatting_contexts
                .insert(
                    entity,
                    InlineFormattingContext::new(inline_level_elements, &style, strut),
                )
                .unwrap();
            return;
        }

        // Table-internal boxes outside of a table are in an anonymous table box.
        // https://www.w3.org/TR/CSS22/tables.html#anonymous-boxes
        if !(style.box_.display.is_table()
            || style.box_.display.is_table_row_group()
            || style.box_.display == Display::TableRow)
        {
            Self::wrap_table_children(
                entity,
                Display::Table,
                &mut hierarchy,
                &entities,
                &mut computed_values,
                &style,
            );
        }

        // push last anonymous block, should there be one
        if !inline_level_elements.is_empty() {
            let continued = Self::is_continued(entity, &style, &hierarchy, &computed_values);
            let anonymous = Self::build_anonymous_block(
                &entities,
                &mut inline_formatting_contexts,
                &mut computed_values,
                &inline_level_elements,
                &style,
                strut,
                continued,
            );
            hierarchy.append_child(entity, anonymous);
            for child in anchored {
                hierarchy.append_child(anonymous, child);
            }
        }

        // What is no part of a table is in an anonymous cell in one, and what follows each other is
        // in the same cell. What cells follow each other outside of a row is in the same row.
        let has_rows = style.box_.display.is_table() || style.box_.display.is_table_row_group();
        for (wrapper, needed) in [
            (Display::TableCell, has_rows || style.box_.display == Display::TableRow),
            (Display::TableRow, has_rows),
        ] {
            if needed {
                Self::wrap_table_children(entity, wrapper, &mut hierarchy, &entities, &mut computed_values, &style);
            }
        }

        Self::wrap_column_rows(entity, &style, &mut hierarchy, &entities, &mut computed_values);

        hierarchy.ensure_parent(entity);
        self.inherit_transform_scope(entity, &hierarchy, &computed_values);

        let mut root_node = self.world.write_resource::<RootNode>();
        *root_node = RootNode(Some(entity));
    }

    fn shift_relatively(&self, owner: Entity, entities: &[Entity], style: &ComputedValues) {
        InlineShifts::fetch(&self.world).apply(owner, entities, style);
    }

    // called on bottom-up traversal
    /// The runs that make room for the margin, the border and the padding at the start and at the
    /// end of the line (in the direction of the text) of an inline box. The ones of the border and
    /// the padding have the background of the box.
    fn inline_edges<'a>(&mut self, node: &'a impl AbstractNode<'a>) -> [Option<Entity>; 4] {
        use crate::style::properties::computed::PixelLength;
        let style = node.style();
        if style.box_.display != Display::Inline
            || style.text.writing_mode != crate::style::properties::specified::WritingMode::HorizontalTb
        {
            return [None; 4];
        }
        let position = &style.position;
        let zero = PixelLength(0.0);
        let rtl = style.text.direction == crate::style::properties::specified::Direction::Rtl;
        let (margin_left, margin_right) =
            (style.margin.margin_left.absolute(zero, zero), style.margin.margin_right.absolute(zero, zero));
        let (padding_left, padding_right) = (position.padding_left.absolute(zero), position.padding_right.absolute(zero));
        let (border_left, border_right) = (position.used_border_left_width(), position.used_border_right_width());
        let (start, end) = if rtl {
            ((margin_right, padding_right + border_right), (padding_left + border_left, margin_left))
        } else {
            ((margin_left, padding_left + border_left), (padding_right + border_right, margin_right))
        };
        if start == (Px::ZERO, Px::ZERO) && end == (Px::ZERO, Px::ZERO) {
            return [None; 4];
        }
        let own = crate::style::properties::color::color_to_paint(style.background.background_color);
        let outer = inline_background(node);
        let inner = if own.alpha() > 0 { Some(own) } else { outer };
        let mut make = |this: &mut Self, width: PixelLength, background, edges| -> Option<Entity> {
            if width == Px::ZERO {
                return None;
            }
            let entity = this.build_text_entity(style.clone(), "\u{2060}").0;
            let font_size = style.sizing.font_size.to_px();
            if let Some(run) = this.world.write_storage::<components::TextRun>().get_mut(entity) {
                if font_size > 0.0 {
                    run.face.fallback.blank = width.to_px() / font_size * 1000.0;
                }
                run.background = background;
                run.edges = edges;
                run.decoration = Default::default();
            }
            Some(entity)
        };
        [
            make(self, start.0, outer, None),
            make(self, start.1, inner, edges_of(&style, !rtl, rtl)),
            make(self, end.0, inner, edges_of(&style, rtl, !rtl)),
            make(self, end.1, outer, None),
        ]
    }

    /// Whether a box in vertical text has a margin, a border or a padding at its start or its end.
    fn has_vertical_ends(style: &ComputedValues) -> bool {
        let zero = crate::style::properties::computed::PixelLength(0.0);
        let (position, margin) = (&style.position, &style.margin);
        Flow::from(style.text.writing_mode).is_vertical()
            && [
                margin.margin_top.absolute(zero, zero),
                margin.margin_bottom.absolute(zero, zero),
                position.padding_top.absolute(zero),
                position.padding_bottom.absolute(zero),
                position.used_border_top_width(),
                position.used_border_bottom_width(),
            ]
            .iter()
            .any(|&width| width != zero)
    }

    fn build_inline_formatting_context<'a>(&mut self, node: &'a impl AbstractNode<'a>) {
        let LayoutEntity(self_entity) = node.layout_entity().unwrap();
        let strut = self.strut(&node.style());
        let mut inline_formatting_context =
            InlineFormattingContext::new(vec![], &node.style(), strut);
        let mut has_absolutes = false;
        for child in node.layout_children() {
            let child_entity = match child.layout_entity() {
                Some(LayoutEntity(entity)) => entity,
                None => continue,
            };

            let call = self.world.read_storage::<components::FootnoteCall>().get(child_entity).copied();
            if let Some(call) = call {
                inline_formatting_context.elements.push(call.0);
                continue;
            }

            let child_style = child.style();
            // (like a block-level box below: `build_blocks` takes it out of the text, and has to
            // know which text it is behind)
            if child_style.box_.position.is_out_of_flow() {
                has_absolutes = true;
                inline_formatting_context.elements.push(child_entity);
                continue;
            }

            if child_style.box_.display.is_atomic_inline() {
                inline_formatting_context.elements.push(child_entity);
                self.shift_relatively(child_entity, &[child_entity], &child_style);
                continue;
            }

            // A block-level box in an inline box stays a box of its own (its formatting context is
            // not merged into the line): `build_blocks` splits the inline box around it when the
            // block that contains them is built.
            if child_style.box_.display.is_block_level() {
                inline_formatting_context.elements.push(child_entity);
                continue;
            }

            // merge child's InlineFormattingContext into the current context
            if let Some(InlineFormattingContext { elements, .. }) = self.world.write_storage().remove(child_entity)
            {
                // a relatively positioned inline box moves everything in it
                self.shift_relatively(child_entity, &elements, &child_style);
                inline_formatting_context
                    .elements
                    .extend_from_slice(&elements);
                continue;
            }

            // a formula is placed on the line as a whole, like an `inline-block`
            if self.world.read_storage::<MathNode>().contains(child_entity) {
                self.shift_relatively(child_entity, &[child_entity], &child_style);
            }
            inline_formatting_context.elements.push(child_entity);
        }

        let is_empty = inline_formatting_context.elements.is_empty() || has_absolutes && {
            let styles = self.world.read_storage::<ComputedValues>();
            inline_formatting_context.elements.iter().all(|&element| {
                styles.get(element).is_some_and(|style| style.box_.position.is_out_of_flow())
            })
        };
        if is_empty {
            // insert strut
            inline_formatting_context
                .elements
                .push(self.build_text_entity(node.style(), "").0);
        }
        // (the ends of a box take no room in vertical text, but there is a line if it has any)
        if Self::has_vertical_ends(&node.style()) {
            let is_bare = {
                let (text_runs, styles) = (self.world.read_storage(), self.world.write_storage());
                !Self::has_line(&inline_formatting_context.elements, &text_runs, &styles)
            };
            if is_bare {
                let end = self.build_text_entity(node.style(), components::FootnoteCall::SUPPRESSED_TEXT).0;
                inline_formatting_context.elements.push(end);
            }
        }

        // The margin, border and padding at the ends of an inline box take room on the line: they
        // are runs of a zero-width character that is as wide as they are.
        {
            let [margin_start, padding_start, padding_end, margin_end] = self.inline_edges(node);
            let rtl = node.style().text.direction == crate::style::properties::specified::Direction::Rtl;
            // the ends of a box that does not wrap are part of the text that does not wrap
            let region = nowrap_region(node);
            let elements = &mut inline_formatting_context.elements;
            let mut text_runs = self.world.write_storage::<components::TextRun>();
            // the padding is around the content and the margin is around both
            for (start, end) in [(padding_start, padding_end), (margin_start, margin_end)] {
                let (first, last) = (elements[0], elements[elements.len() - 1]);
                for (edge, is_start) in [(start, true), (end, false)] {
                    if let Some(run) = edge.and_then(|edge| text_runs.get_mut(edge)) {
                        run.inline_edge =
                            Some(components::InlineEdge { start: is_start, right: is_start == rtl, first, last });
                        run.nowrap_region = region;
                    }
                }
                elements.splice(0..0, start);
                elements.extend(end);
            }
        }

        if let ParsedData::Element(element) = node.html_data()
            && super::anchors::id(element).is_some()
        {
            self.world
                .write_storage::<super::anchors::InlineSources>()
                .insert(self_entity, super::anchors::InlineSources(inline_formatting_context.elements.clone()))
                .unwrap();
        }

        // `unicode-bidi` (e.g. from the `dir` attribute or `<bdo>`) is implemented by bidi
        // control characters around the contents of the element, which are zero-width text runs
        // of their own.
        let style = node.style();
        if let Some((open, close)) = style
            .box_
            .unicode_bidi
            .control_characters(style.text.direction)
        {
            let open = self.build_text_entity(style.clone(), open).0;
            let close = self.build_text_entity(style, close).0;
            let mut text_runs = self.world.write_storage::<TextRun>();
            for control in [open, close] {
                if let Some(run) = text_runs.get_mut(control) {
                    run.bidi_control = true;
                }
            }
            inline_formatting_context.elements.insert(0, open);
            inline_formatting_context.elements.push(close);
        }

        self.world
            .write_storage()
            .insert(self_entity, inline_formatting_context)
            .unwrap();
    }

    // called on bottom-up traversal
    fn build_math_node<'a>(&mut self, node: &'a impl AbstractNode<'a>) {
        use formel::host::{MathElement, NodeKind, TokenText, token_text};

        let ParsedData::Element(element_data) = node.html_data() else {
            return;
        };
        let LayoutEntity(entity) = node.layout_entity().unwrap();
        let style = node.style();
        let font_name = self.match_math_font(&style).postscript_name();

        let kind = if element_data.name.ns == ns!(mathml) {
            NodeKind::Math(MathElement::from_local_name(&element_data.name.local))
        } else {
            // e.g. HTML inside `<mtext>`
            NodeKind::Foreign
        };
        let is_token = matches!(kind, NodeKind::Math(element) if element.is_token());

        let attributes: HashMap<String, String> = element_data
            .attributes
            .borrow()
            .iter()
            .filter(|(name, _)| name.ns == ns!())
            .map(|(name, attr)| (name.local.to_string(), attr.value.to_string()))
            .collect();

        let math_nodes = WriteStorage::<MathNode>::fetch(&self.world);
        let text_runs = WriteStorage::<TextRun>::fetch(&self.world);
        let images = self.world.read_storage::<components::ImageBox>();
        let mut children = Vec::new();
        let mut raw_text = String::new();
        // the text and the foreign content of a token, in order
        let mut pieces: Vec<Result<String, Entity>> = Vec::new();
        let mut piece_text = String::new();
        for child in node.children() {
            let Some(LayoutEntity(child_entity)) = child.layout_entity() else {
                continue;
            };
            if let Some(text_run) = text_runs.get(child_entity) {
                raw_text.push_str(&text_run.text);
                piece_text.push_str(&text_run.text);
            } else if let Some(child_node) = math_nodes.get(child_entity) {
                if is_token && child_node.kind == NodeKind::Foreign {
                    // only replaced content (an image) is laid out inside a token; other HTML
                    // is left out
                    if images.contains(child_entity) {
                        if !piece_text.is_empty() {
                            pieces.push(Ok(std::mem::take(&mut piece_text)));
                        }
                        pieces.push(Err(child_entity));
                    }
                } else {
                    children.push(child_entity);
                }
            }
        }
        if !piece_text.is_empty() {
            pieces.push(Ok(piece_text));
        }
        let has_foreign = pieces.iter().any(Result::is_err);

        let (text, dotless, segments) = match kind {
            NodeKind::Math(element) if is_token => {
                let TokenText { text, dotless } =
                    token_text(element, &raw_text, style.math.math_variant.into());
                let segments = has_foreign.then(|| {
                    // Formel's substitutions map one character to one character. Split the
                    // transformed token at the original boundaries so math-auto and dtls see
                    // the entire token, even with an image between two text runs.
                    let mut transformed = text.chars();
                    pieces
                        .into_iter()
                        .map(|piece| match piece {
                            Ok(raw) => MathSegment::Text(transformed.by_ref().take(raw.chars().count()).collect()),
                            Err(entity) => MathSegment::Foreign(entity),
                        })
                        .collect()
                });
                (Some(text), dotless, segments)
            }
            _ => (None, false, None),
        };
        drop((math_nodes, text_runs, images));

        self.world
            .write_storage::<MathNode>()
            .insert(
                entity,
                MathNode {
                    kind,
                    children,
                    text,
                    dotless,
                    attributes,
                    segments,
                    font_name,
                },
            )
            .unwrap();

        if element_data.name == QualName::new(None, ns!(mathml), local_name!("math")) {
            self.in_math = false;
        }
    }
}

#[cfg(test)]
pub mod test {
    use super::*;

    use crate::simple_dom::{Quantity::Px, div, p, span, text};

    use crate::style::properties::computed::{ComputedValues, FontStyle, FontWeight, GenericSize};

    #[test]
    fn font_match_cache_reuses_equivalent_family_lists() {
        let mut constructor = EntityConstructor::new(World::new(), PathBuf::new());
        let mut style = ComputedValues::default();
        Arc::make_mut(&mut style.font).font_family =
            vec![FontFamily::Named("TeX Gyre Termes".into()), FontFamily::Serif];
        let mut equivalent = style.clone();
        Arc::make_mut(&mut equivalent.sizing).font_size = super::Px(24.0);

        let font = constructor.match_font(&style);
        assert!(Arc::ptr_eq(&font, &constructor.match_font(&equivalent)));
        assert_eq!(constructor.font_match_cache.len(), 1);

        Arc::make_mut(&mut equivalent.font).font_weight = FontWeight::BOLD;
        constructor.match_font(&equivalent);
        Arc::make_mut(&mut equivalent.font).font_style = FontStyle::Italic;
        constructor.match_font(&equivalent);
        assert_eq!(constructor.font_match_cache.len(), 3);
    }

    #[test]
    fn test_block_flow_creation_from_dom_tree() {
        let html = div(vec![div(vec![])]);
        let world = html.construct();
        let hierarchy = ecs_hierarchy::Hierarchy::fetch(&world);

        assert!(hierarchy.child(html.entity()).is_none());
        assert_eq!(hierarchy.children(html.entity()).collect::<Vec<_>>(), [html[0].entity()]);
        assert_eq!(hierarchy.child(html[0].entity()).unwrap().parent(), html.entity());
    }

    #[test]
    fn test_inline_flow_creation_from_dom_tree() {
        let html = div(vec![text("a"), text("b")]);
        let world = html.construct();

        let inline_fmt = world.read_storage();
        let InlineFormattingContext { elements, .. } = html.get(&inline_fmt);

        assert_eq!(elements, &[html[0].entity(), html[1].entity()]);
    }

    #[test]
    fn test_nested_inline_flow_creation_from_dom_tree() {
        let html = div(vec![div(vec![text("a"), text("b")])]);
        let world = html.construct();
        let hierarchy = ecs_hierarchy::Hierarchy::fetch(&world);

        assert_eq!(hierarchy.children(html.entity()).collect::<Vec<_>>(), [html[0].entity()]);
        assert_eq!(hierarchy.children(html[0].entity()).count(), 0);

        let inline_fmt = world.read_storage();
        let InlineFormattingContext { elements, .. } = html[0].get(&inline_fmt);
        assert_eq!(elements, &[html[0][0].entity(), html[0][1].entity()]);
    }

    #[test]
    fn test_nested_inlines() {
        let html = div(vec![
            span(vec![span(vec![text("Abc")]), span(vec![text("efg")])]),
            span(vec![text("hij")]),
        ]);
        let world = html.construct();

        let inline_fmt = world.read_storage();
        let InlineFormattingContext { elements, .. } = html.get(&inline_fmt);
        assert_eq!(
            elements,
            &[
                html[0][0][0].entity(),
                html[0][1][0].entity(),
                html[1][0].entity()
            ]
        )
    }

    #[test]
    fn test_text_run_creation_from_text_node() {
        let html = text("Hello World!");
        let world = html.construct();
        let text_run = world.read_storage();
        let components::TextRun { text, .. } = html.get(&text_run);
        assert_eq!(text, "Hello World!");
    }

    #[test]
    fn test_anonymous_block_box_for_text_node_creation() {
        let html = div(vec![div(vec![]), text("Hello World!")]);
        let world = html.construct();
        let hierarchy = ecs_hierarchy::Hierarchy::fetch(&world);
        let children: Vec<_> = hierarchy.children(html.entity()).collect();

        assert_eq!(children.len(), 2);
        assert_eq!(children[0], html[0].entity());
        assert_ne!(children[1], html[1].entity());
        let inline_fmt = world.read_storage();
        let InlineFormattingContext { elements, .. } = inline_fmt.get(children[1]).unwrap();
        assert_eq!(elements, &[html[1].entity()]);
    }

    #[test]
    fn test_nested_block_level_elements_creation() {
        let html = div(vec![
            p(vec![text("Something")]),
            div(vec![p(vec![text("something nested")])]),
            p(vec![text("something else")]),
        ]);
        let world = html.construct();
        let hierarchy = ecs_hierarchy::Hierarchy::fetch(&world);
        assert_eq!(
            hierarchy.children(html.entity()).collect::<Vec<_>>(),
            [html[0].entity(), html[1].entity(), html[2].entity()],
        );
        assert_eq!(
            hierarchy.children(html[1].entity()).collect::<Vec<_>>(),
            [html[1]["p"].entity()],
        );

        let inline_fmt = world.read_storage();
        let InlineFormattingContext { elements, .. } = html[1]["p"].get(&inline_fmt);

        assert_eq!(elements, &[html[1]["p"][0].entity()])
    }

    #[test]
    fn elements_with_the_same_parent_style_and_rules_share_their_style() {
        fn styled(constructor: &mut FlowConstructor, node: &DomRef, out: &mut Vec<(String, ComputedValues)>) {
            constructor.compute_style(node);
            if let Some(element) = node.clone().into_element_ref() {
                let text: String = crate::tree::TreeLinked::children(node).filter_map(|child| match &child.html_data {
                    ParsedData::Text(text) => Some(text.borrow().to_string()),
                    _ => None,
                }).collect();
                if element.name.local == local_name!("p") {
                    out.push((text, NodeData::style(node).unwrap()));
                }
            }
            for child in crate::tree::TreeLinked::children(node) {
                styled(constructor, &child, out);
            }
        }
        let mut styles = Styles::default();
        styles.parse_css("p { margin: 1em } .wide { padding: 2em } section { color: green }");
        let dom = crate::parser::generate_render_tree(
            "<html><body><section><p>a</p><p class=wide>b</p><p>c</p></section>\
             <section><p>d</p><p style='color: red'>e</p><p lang=de>f</p><p class=wide>g</p></section>\
             <table><tr><th><p>h</p></th></tr></table></body></html>",
        );
        let mut constructor = FlowConstructor::with_styles(World::new(), PathBuf::new(), styles);
        let mut found = vec![];
        styled(&mut constructor, &dom, &mut found);
        let style = |text: &str| &found.iter().find(|(t, _)| t == text).unwrap().1;
        let same = |a: &str, b: &str| style(a).identity() == style(b).identity();

        // siblings and cousins with the same rules
        assert!(same("a", "c") && same("a", "d") && same("b", "g"));
        assert!(!same("a", "b"));
        // the `style` attribute and `lang` are the element's own
        assert!(!same("a", "e") && !same("a", "f"));
        assert_ne!(style("e").appearance.color, style("a").appearance.color);
        assert_eq!(style("f").font.lang, crate::style::properties::computed::Language::from_tag("de"));
        assert_ne!(style("a").font.lang, style("f").font.lang);
        // a `th` centers its text, which the `p` in it inherits
        assert!(!same("a", "h"));
    }

    #[test]
    fn test_if_styled_node_has_style_component() {
        let html = div(vec![]).margin_top(Px(10.0));
        let world = html.construct();
        let styles = world.read_storage();
        let style: &ComputedValues = html.get(&styles);

        assert_eq!(style.margin.margin_top, GenericSize::from(Px(10.0)))
    }
}

/// Records the sizes of the `foreignObject` elements of an SVG tree in `islands`.
fn foreign_sizes(group: &usvg::Group, islands: &mut [IslandSpec]) {
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => foreign_sizes(group, islands),
            usvg::Node::Foreign(foreign) => {
                if let Some(island) = islands.get_mut(foreign.handle() as usize) {
                    island.width = foreign.rect().width();
                    island.height = foreign.rect().height();
                }
            }
            usvg::Node::Image(image) => {
                if let usvg::ImageKind::SVG(tree) = image.kind() {
                    foreign_sizes(tree.root(), islands);
                }
            }
            _ => {}
        }
    }
}

/// What an inline box hands to the boxes and the text in it: its offsets (`position: relative`)
/// and its `vertical-align`. An inline box is not a box of the layout, so the line boxes move its
/// content.
struct InlineShifts<'a> {
    offsets: WriteStorage<'a, components::RelativeOffset>,
    aligns: WriteStorage<'a, components::VerticalAlignment>,
    steps: specs::ReadStorage<'a, components::ElementAlign>,
}

impl<'a> InlineShifts<'a> {
    fn fetch(world: &'a World) -> Self {
        InlineShifts {
            offsets: world.write_storage(),
            aligns: world.write_storage(),
            steps: world.read_storage(),
        }
    }

    /// Gives `entities`, the content of the inline box `owner` with the style `style`, the
    /// offsets and the alignment of the box.
    fn apply(&mut self, owner: Entity, entities: &[Entity], style: &ComputedValues) {
        if style.box_.position == PositionSpec::Relative {
            let pos = &style.position;
            let inset = components::Inset {
                left: pos.left,
                right: pos.right,
                top: pos.top,
                bottom: pos.bottom,
            };
            for &entity in entities {
                if let Ok(entry) = self.offsets.entry(entity) {
                    entry.or_insert_with(Default::default).0.push(inset);
                }
            }
        }
        if let Some(&components::ElementAlign(step)) = self.steps.get(owner) {
            for &entity in entities {
                if let Ok(entry) = self.aligns.entry(entity) {
                    entry.or_insert_with(Default::default).0.push(step);
                }
            }
        }
    }
}

fn html_dimension(value: &str) -> Option<(f32, &'static str)> {
    let value = value.trim_start();
    let end = value.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(value.len());
    let number: f32 = value[..end].parse().ok()?;
    let unit = if value[end..].starts_with('%') { "%" } else { "px" };
    number.is_finite().then_some((number, unit))
}

/// The presentational hint of the `width` and `height` attributes of an `<img>`, `<object>`, `<embed>`, `<video>` or `<iframe>`: a number of
/// pixels or a percentage (HTML 2.4.4.4 "rules for parsing dimension values": what follows the
/// number, apart from a `%`, is ignored).
/// The clip of the `overflow` of a box, if it has one that clips.
///
/// `overflow` does not apply to inline boxes that are not replaced, nor to the internal table
/// boxes other than cells and captions. The one of the root element and the one of `body` (if the
/// root has none) is the one of the viewport, which on paper is the page: it clips nothing.
fn overflow_clip(node: &DomRef, style: &ComputedValues, not_inline: bool) -> Option<components::OverflowClip> {
    let (x, y) = style.box_.overflow();
    if !not_inline || !(x.clips() || y.clips()) {
        return None;
    }
    if matches!(
        style.box_.display,
        Display::None
            | Display::Contents
            | Display::TableRow
            | Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableColumn
            | Display::TableColumnGroup
    ) {
        return None;
    }
    let parent = node.parent();
    let is_root = parent.as_ref().is_some_and(|parent| matches!(parent.html_data, ParsedData::Document(_)));
    if is_root {
        return None;
    }
    let is_body = matches!(&node.html_data, ParsedData::Element(element) if &*element.name.local == "body");
    if is_body {
        let root_clips = parent
            .as_ref()
            .and_then(|root| NodeData::style(root))
            .is_some_and(|root| { let (rx, ry) = root.box_.overflow(); rx.clips() || ry.clips() });
        if !root_clips {
            return None;
        }
    }
    let position = &style.position;
    Some(components::OverflowClip {
        x: x.clips(),
        y: y.clips(),
        border: components::EdgeValues {
            top: position.used_border_top_width(),
            left: position.used_border_left_width(),
            bottom: position.used_border_bottom_width(),
            right: position.used_border_right_width(),
        },
        radius: components::CornerRadii {
            top_left: position.border_top_left_radius,
            top_right: position.border_top_right_radius,
            bottom_right: position.border_bottom_right_radius,
            bottom_left: position.border_bottom_left_radius,
        },
    })
}

fn image_size_hint(element: &ElementData) -> Option<PropertyDeclarationBlock> {
    let is_image = matches!(&*element.name.local, "img" | "object" | "embed" | "video");
    if element.name.ns != ns!(html) || (!is_image && element.name.local != local_name!("iframe")) {
        return None;
    }
    let attributes = element.attributes.borrow();
    let mut css = String::new();
    let mut has_percentage = false;
    for name in [local_name!("width"), local_name!("height")] {
        let Some(attribute) = attributes.get(&QualName::new(None, ns!(), name.clone())) else {
            continue;
        };
        let Some((number, unit)) = html_dimension(&attribute.value) else {
            continue;
        };
        has_percentage |= unit == "%";
        css.push_str(&format!("{}: {}{};", &*name, number, unit));
    }
    // Pixel hints on an image also go through the cascade so author CSS can override them
    // without changing the natural dimensions or aspect ratio of the image.
    (has_percentage || (is_image && !css.is_empty()))
        .then(|| PropertyDeclarationBlock::parse_inline(&css))
}

/// The presentational hints of MathML elements. They override the user agent
/// stylesheet, and author CSS can override them in turn.
fn math_hint(element: &ElementData) -> Option<PropertyDeclarationBlock> {
    if element.name.ns != ns!(mathml) {
        return None;
    }
    let attributes = element.attributes.borrow();
    let attribute = |name: &str| -> Option<String> {
        let name = QualName::new(None, ns!(), html5ever::LocalName::from(name));
        Some(attributes.get(&name)?.value.trim().to_owned())
    };
    let mut css = String::new();
    if let Some(displaystyle) = attribute("displaystyle") {
        if displaystyle.eq_ignore_ascii_case("true") {
            css.push_str("math-style: normal;");
        } else if displaystyle.eq_ignore_ascii_case("false") {
            css.push_str("math-style: compact;");
        }
    }
    if let Some(dir) = attribute("dir") {
        match dir.to_ascii_lowercase().as_str() {
            "ltr" => css.push_str("direction: ltr;"),
            "rtl" => css.push_str("direction: rtl;"),
            _ => {}
        }
    }
    if let Some(level) = attribute("scriptlevel") {
        let digits = level.trim_start_matches(['+', '-']);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            if level.starts_with('+') {
                css.push_str(&format!("math-depth: add({digits});"));
            } else if level.starts_with('-') {
                css.push_str(&format!("math-depth: add(-{digits});"));
            } else {
                css.push_str(&format!("math-depth: {digits};"));
            }
        }
    }
    if let Some(size) = attribute("mathsize") {
        let end = size.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(size.len());
        let (number, unit) = size.split_at(end);
        if number.parse::<f32>().is_ok() && matches!(unit.trim(), "%" | "px" | "em" | "ex" | "pt" | "pc" | "in" | "cm" | "mm") {
            css.push_str(&format!("font-size: {number}{};", unit.trim()));
        }
    }
    if let Some(variant) = attribute("mathvariant") {
        if formel::unicode_math::Family::from_mathvariant(&variant).is_some() {
            css.push_str(&format!("-umbruch-math-variant: {variant};"));
        }
    }
    for (attr, property) in [("mathcolor", "color"), ("mathbackground", "background-color")] {
        if let Some(value) = attribute(attr) {
            let mut parser = cssparser::Parser::new(&value);
            if let Ok(color) = parser.parse_entirely(crate::style::properties::computed::Color::parse) {
                use cssparser::ToCss;
                css.push_str(&format!("{property}: {};", color.to_css_string()));
            }
        }
    }
    (!css.is_empty()).then(|| PropertyDeclarationBlock::parse_inline(&css))
}

/// The outermost element, from `node` up, of the text around `node` that does not wrap
/// ([`components::TextRun::nowrap_region`]): none if the text of `node` wraps.
fn nowrap_region<'a, N: AbstractNode<'a>>(node: &N) -> Option<Entity> {
    if node.style().text.white_space.wraps() {
        return None;
    }
    let own = node.layout_entity().map(|LayoutEntity(entity)| entity);
    node.parent_node().and_then(|parent| nowrap_region(&parent)).or(own)
}

/// The `text-autospace` of an element whose font is `font`.
fn autospace(style: &ComputedValues, font: &Font) -> super::text::autospace::Spacing {
    let text = &style.text;
    super::text::autospace::Spacing::new(
        text.text_autospace,
        text.text_autospace_size.0,
        style.sizing.font_size.to_px(),
        font.ideograph_advance(),
    )
}

/// The background color of the nearest inline ancestor of a text that has one (the text is
/// painted on it). The ancestors that are blocks have their own background.
fn inline_background<'a, N: AbstractNode<'a>>(node: &N) -> Option<crate::style::properties::computed::PaintColor> {
    let mut ancestor = node.parent_node();
    while let Some(parent) = ancestor {
        let style = parent.style();
        if !matches!(style.box_.display, Display::Inline) {
            return None;
        }
        let color = crate::style::properties::color::color_to_paint(style.background.background_color);
        if color.alpha() > 0 {
            return Some(color);
        }
        ancestor = parent.parent_node();
    }
    None
}

/// The edges of an inline box, from its style: `None` if it has no border and no vertical padding.
fn edges_of(style: &ComputedValues, left: bool, right: bool) -> Option<components::InlineBoxEdges> {
    use crate::style::properties::computed::PixelLength;
    let position = &style.position;
    let widths = [
        position.used_border_top_width(),
        position.used_border_right_width(),
        position.used_border_bottom_width(),
        position.used_border_left_width(),
    ];
    let zero = PixelLength::ZERO;
    let (padding_top, padding_bottom) = (position.padding_top.absolute(zero), position.padding_bottom.absolute(zero));
    if widths.iter().all(|&width| width == zero) && padding_top == zero && padding_bottom == zero {
        return None;
    }
    let colors = crate::layout::inline_size::decoration_colors(style).border_color;
    Some(components::InlineBoxEdges {
        border: [
            (widths[0], colors.top),
            (widths[1], colors.right),
            (widths[2], colors.bottom),
            (widths[3], colors.left),
        ],
        padding_top,
        padding_bottom,
        left,
        right,
    })
}

/// The border and the vertical padding of the nearest inline ancestor of a text that has them.
fn inline_box_edges<'a, N: AbstractNode<'a>>(node: &N) -> Option<components::InlineBoxEdges> {
    let mut ancestor = node.parent_node();
    while let Some(parent) = ancestor {
        let style = parent.style();
        if !matches!(style.box_.display, Display::Inline) {
            return None;
        }
        if let Some(edges) = edges_of(&style, false, false) {
            return Some(edges);
        }
        ancestor = parent.parent_node();
    }
    None
}

/// The bar of a `<progress>` and of a `<meter>`: a background that is filled up to the part of the
/// `value` in the range of the element (an indeterminate `<progress>` has no value and is empty).
fn gauge_hint(element: &ElementData) -> Option<PropertyDeclarationBlock> {
    let is_meter = *element.name.local == *"meter";
    if !is_meter && *element.name.local != *"progress" {
        return None;
    }
    let number = |name: &str| -> Option<f64> {
        let attributes = element.attributes.borrow();
        let value = attributes.get(&QualName::new(None, ns!(), html5ever::LocalName::from(name)))?.value.trim().parse::<f64>().ok()?;
        value.is_finite().then_some(value)
    };
    let min = if is_meter { number("min").unwrap_or(0.0) } else { 0.0 };
    let max = number("max").filter(|&max| max > min).unwrap_or(if is_meter { min.max(1.0) } else { 1.0 });
    let fraction = match number("value") {
        Some(value) => ((value - min) / (max - min)).clamp(0.0, 1.0),
        None => 0.0,
    };
    let percent = (fraction * 100.0 * 100.0).round() / 100.0;
    let fill = if is_meter { "#3a9d3a" } else { "#2b7de9" };
    Some(PropertyDeclarationBlock::parse_inline(&format!(
        "background: linear-gradient(to right, {fill} {percent}%, #e3e3e3 {percent}%)"
    )))
}

/// The presentational hint of the `type` attribute of `<ol>`, `<ul>` and `<li>`: the
/// `list-style-type`.
/// https://html.spec.whatwg.org/multipage/rendering.html#lists
fn list_type_hint(node: &DomRef, element: &ElementData) -> Option<PropertyDeclarationBlock> {
    let local = &element.name.local;
    let is_ordered = |element: &ElementData| *element.name.local == *"ol";
    let kind = if is_ordered(element) {
        true
    } else if *local == local_name!("ul") {
        false
    } else if *local == *"li" {
        // the kind of the list the item is in
        let parent = node.parent()?.into_element_ref()?;
        is_ordered(&parent)
    } else {
        return None;
    };
    let value = element.attributes.borrow().get(&QualName::new(None, ns!(), local_name!("type")))?.value.to_string();
    let style = if kind {
        // the values of an ordered list are case sensitive
        match value.as_str() {
            "1" => "decimal",
            "a" => "lower-alpha",
            "A" => "upper-alpha",
            "i" => "lower-roman",
            "I" => "upper-roman",
            _ => return None,
        }
    } else {
        match value.to_ascii_lowercase().as_str() {
            "disc" => "disc",
            "circle" => "circle",
            "square" => "square",
            _ => return None,
        }
    };
    Some(PropertyDeclarationBlock::parse_inline(&format!("list-style-type: {}", style)))
}

/// The presentational hints of the `cellspacing` attribute of a `<table>` (`border-spacing`) and
/// of its `cellpadding` attribute, which is the `padding` of the cells of the table.
fn table_hint(node: &DomRef, element: &ElementData) -> Option<PropertyDeclarationBlock> {
    let number = |element: &ElementData, name| -> Option<u32> {
        let attributes = element.attributes.borrow();
        let value = attributes.get(&QualName::new(None, ns!(), name))?.value.to_string();
        let value = value.trim_start();
        let end = value.find(|c: char| !c.is_ascii_digit()).unwrap_or(value.len());
        value[..end].parse().ok()
    };
    if element.name.ns != ns!(html) {
        return None;
    }
    let local = &element.name.local;
    let cell = *local == local_name!("td") || *local == local_name!("th");
    let table = *local == local_name!("table");
    let mut css = String::new();
    if table || cell || *local == local_name!("col") || *local == local_name!("colgroup") {
        let attributes = element.attributes.borrow();
        if let Some((width, unit)) = attributes
            .get(&QualName::new(None, ns!(), local_name!("width")))
            .and_then(|attribute| html_dimension(&attribute.value))
        {
            css.push_str(&format!("width: {width}{unit};"));
        }
    }
    if table && let Some(spacing) = number(element, local_name!("cellspacing")) {
        css.push_str(&format!("border-spacing: {spacing}px;"));
    }
    if cell {
        let mut ancestor = node.parent();
        while let Some(parent) = ancestor {
            if let Some(parent_element) = parent.clone().into_element_ref()
                && parent_element.name.ns == ns!(html)
                && parent_element.name.local == local_name!("table")
            {
                if let Some(padding) = number(&parent_element, local_name!("cellpadding")) {
                    css.push_str(&format!("padding: {padding}px;"));
                }
                break;
            }
            ancestor = parent.parent();
        }
    }
    (!css.is_empty()).then(|| PropertyDeclarationBlock::parse_inline(&css))
}

/// What decides which boxes span the columns of a container, when the box tree is built: see
/// `BlockFormattingContext::wrap_column_rows` (and `taffy_layout::flow`, which finds the
/// spanners that are left, in a container with a height).
mod spanning {
    use super::{ComputedValues, Display, Entity, GenericSize, HierarchyMut, WriteStorage};
    use crate::style::properties::computed::{ColumnWidth, Float, LengthPercentage, PixelLength as Px};
    use crate::style::properties::specified::{ColumnCount, ColumnSpan, Overflow, WritingMode};

    pub fn horizontal(style: &ComputedValues) -> bool {
        style.text.writing_mode == WritingMode::HorizontalTb
    }

    pub fn out_of_flow(style: &ComputedValues) -> bool {
        style.box_.position.is_out_of_flow()
    }

    /// Whether the height of a box is the one of its content.
    pub fn content_height(style: &ComputedValues) -> bool {
        let auto = |size: &GenericSize| matches!(size, GenericSize::Auto);
        auto(&style.position.height)
            && style.position.max_height.fits_content()
            && (style.position.min_height.fits_content() || style.position.min_height.absolute(Px(1.0), Px(0.0)) == Px(0.0))
            && style.box_.aspect_ratio == Default::default()
    }

    /// An in-flow block-level box with `column-span: all`.
    pub fn is_spanner(style: &ComputedValues) -> bool {
        style.layout.column_span == ColumnSpan::All
            && horizontal(style)
            && style.page.float == Float::None
            && !out_of_flow(style)
            && matches!(
                style.box_.display,
                Display::Block | Display::ListItem | Display::Flex | Display::Grid | Display::Table
            )
    }

    pub fn is_spanner_in(entity: Entity, computed_values: &WriteStorage<ComputedValues>) -> bool {
        computed_values.get(entity).is_some_and(is_spanner)
    }

    /// Whether the spanners in a box span the columns around it: the box is a block in the flow
    /// that is split between its kids (no height, not a container of another kind), and does
    /// not start a formatting context (`overflow`) or contain boxes with `position: fixed`
    /// (`transform`). (`Extractor::passes_spanners` says the same of the box tree of the layout.)
    pub fn passes(style: &ComputedValues) -> bool {
        let visible = |overflow| matches!(overflow, Overflow::Visible | Overflow::Clip);
        matches!(style.box_.display, Display::Block | Display::ListItem)
            && horizontal(style)
            && style.page.float == Float::None
            && !out_of_flow(style)
            && content_height(style)
            && visible(style.box_.overflow_x)
            && visible(style.box_.overflow_y)
            && style.effects.transform.0.is_empty()
            && style.layout.column_count == ColumnCount::Auto
            && style.layout.column_width == ColumnWidth::Auto
            && !style.box_.columns_in_rows
    }

    /// Whether a box has a spanner in it that spans the columns around it.
    pub fn contains_spanner(entity: Entity, hierarchy: &HierarchyMut, computed_values: &WriteStorage<ComputedValues>) -> bool {
        hierarchy.children(entity).any(|kid| {
            computed_values.get(kid).is_some_and(|style| is_spanner(style) || (passes(style) && contains_spanner(kid, hierarchy, computed_values)))
        })
    }

    /// Whether a kid of the content of a container with columns is cut by a spanner in it.
    pub fn cut(entity: Entity, hierarchy: &HierarchyMut, computed_values: &WriteStorage<ComputedValues>) -> bool {
        computed_values.get(entity).is_some_and(passes) && contains_spanner(entity, hierarchy, computed_values)
    }

    /// The style of a part of a block that is cut around spanners: the first part has the top
    /// of the block, the last one its bottom.
    pub fn part_style(style: &ComputedValues, first: bool, last: bool) -> ComputedValues {
        use std::sync::Arc;
        let mut part = style.clone();
        let zero = LengthPercentage::from(Px(0.0));
        let position = Arc::make_mut(&mut part.position);
        let margin = Arc::make_mut(&mut part.margin);
        let page = Arc::make_mut(&mut part.page);
        if !first {
            position.padding_top = crate::style::properties::computed::Padding::Length(zero);
            position.border_top_width = Px(0.0);
            position.border_top_left_radius = zero;
            position.border_top_right_radius = zero;
            margin.margin_top = GenericSize::zero();
            page.break_before = Default::default();
            page.bookmark_level = Default::default();
            page.bookmark_label = Default::default();
        }
        if !last {
            position.padding_bottom = crate::style::properties::computed::Padding::Length(zero);
            position.border_bottom_width = Px(0.0);
            position.border_bottom_left_radius = zero;
            position.border_bottom_right_radius = zero;
            margin.margin_bottom = GenericSize::zero();
            page.break_after = Default::default();
        }
        if !first {
            // what a box has once is the first part's
            let box_ = Arc::make_mut(&mut part.box_);
            if box_.display == Display::ListItem {
                box_.display = Display::Block;
            }
            let generated = Arc::make_mut(&mut part.generated);
            generated.counter_reset = Default::default();
            generated.counter_increment = Default::default();
            generated.counter_set = Default::default();
            generated.string_set = Default::default();
        }
        part
    }
}
