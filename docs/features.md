# Features

What Umbruch supports, property by property, and what it does not. The
[README](../README.md) says what it is for and how to install and use it.

Anything not listed here is not supported; the open issues track the known gaps.
Unsupported declarations, rules and at-rules (`@supports`, `@layer`, ...) are logged as warnings with the rule they are in, and ignored. The command line shows warnings and errors by default (`RUST_LOG` changes that).

## Contents

- [HTML and resources](#html-and-resources)
- [Images and SVG](#images-and-svg)
- [CSS rules and values](#css-rules-and-values)
- [Layout](#layout)
- [Painting and color](#painting-and-color)
- [Typography](#typography)
- [Text shaping and fonts](#text-shaping-and-fonts)
- [Generated content and counters](#generated-content-and-counters)
- [Paged media](#paged-media)
- [Fragmentation of tables and containers](#fragmentation-of-tables-and-containers)
- [MathML](#mathml)
- [PDF output](#pdf-output)
- [Not supported](#not-supported)

## HTML and resources

| Feature | Support |
| --- | --- |
| Parsing | HTML5 (`html5ever`), `lang` and `dir`, `<title>`. |
| Presentational attributes | `width` and `height` of `img`, `object`, `embed`, `video` and `iframe` (pixels and percentages), `cellspacing` and `cellpadding` of tables. |
| Default styles | Default styles for common HTML elements and static controls |
| Attributes that change the output | `href` (external links and `#id` links inside the document), `style`, `colspan`, `rowspan`, `<ol start>`, `<ol type>`, `<ul type>`, `<li type>`, `<li value>`, `<progress>` and `<meter>` (a bar), `<col>` widths. |
| Nesting | elements nested deeper than 512 levels (as in browsers) are flattened at that depth instead of overflowing the stack. |
| Stylesheets | Local stylesheets and resource-root confinement |

<details>
<summary>Default styles</summary>

Default styles cover sectioning elements, headings, paragraphs, blocks, preformatted text, lists, tables (including captions and column groups), links, phrasing elements, figures, `details` and form controls. Controls are static; `input` displays its `value`.

</details>

<details>
<summary>Stylesheets</summary>

`<style>` and local `<link rel="stylesheet">` are supported, and both can `@import` local style sheets, with media queries. All external resources must resolve inside the document directory or `--resource-root`, including after resolving symlinks and `..`. Absolute paths are subject to the same restriction. Missing and inaccessible files produce the same error.

An `@import` must come before the other rules of its style sheet, and its rules apply as if they were written in its place. URLs are relative to the style sheet that they are in. A style sheet that imports itself is not read again; imports are followed 32 levels deep and up to 1000 files. **Limits:** an `@import` with `layer` or `supports()` is ignored, with a warning. Style sheets must be UTF-8.

</details>

## Images and SVG

| Feature | Support |
| --- | --- |
| Images | JPEG, PNG, GIF, WebP and SVG; local files and data URIs; ICC profiles |
| SVG | Vector shapes, gradients, patterns, masks, text and inline SVG; HTML/MathML in foreignObject |
| Gouraud triangle meshes in SVG | Umbruch extension: compact and per-triangle Gouraud meshes |
| SVG and XHTML as the input | XML parsing for XHTML and SVG; standalone SVG-to-PDF |

<details>
<summary>Images</summary>

- JPEG (gray, RGB, CMYK; baseline or progressive) and non-interlaced PNG without an alpha channel are embedded directly, including PNG with a transparent color or one transparent palette entry.
- Other PNG, GIF and WebP images are decoded to raw pixels; 16-bit samples are reduced to 8 bits and transparency uses a soft mask. Only the first animation frame is drawn.
- JPEG, PNG and WebP ICC profiles are retained and deduplicated; invalid profiles are ignored with a warning. Untagged images use sRGB. PNG Display P3 `cICP` is supported; gamma and chromaticity chunks are ignored.
- Formats are detected from file contents. Images respect CSS and HTML dimensions and intrinsic proportions; by default they fit and center in their box. SVG remains vector.

</details>

<details>
<summary>SVG</summary>

- Parsed with `usvg`: shapes, paths, strokes, gradients (including `spreadMethod`), patterns, clipping, masks, group opacity, blend modes, transforms, `use`, `symbol`, embedded raster images and HarfBuzz-shaped text.
- Solid-painted text remains selectable; gradient/pattern text becomes outlines.
- Inline SVG uses the document DOM, cascade, selectors, fonts and `currentColor`; references can cross SVG elements (e.g. hidden sprites).
- Inline `foreignObject` supports HTML, MathML and nested SVG, laid out with document styles and fonts and painted with surrounding SVG transforms, clips and masks.
- **Limits:** filters are ignored; inline SVG style-attribute `!important` does not override stylesheet importance. SVG loaded as an image cannot use `foreignObject`. Links and accessibility tags inside `foreignObject` are unsupported.

</details>

<details>
<summary>Gouraud triangle meshes in SVG</summary>

Umbruch-specific extension: `<g data-umbruch-mesh="gouraud">` becomes PDF type 4 shadings, avoiding seams between triangles.

| Encoding | Syntax |
| --- | --- |
| Compact | `data-vertices`: x, y, r, g, b, a per vertex; `data-triangles`: three indices per triangle; whitespace or comma separated; no children |
| Per triangle | Child `<path d="M x0 y0 L x1 y1 L x2 y2 Z" data-colors="r0,g0,b0,a0;r1,g1,b1,a1;r2,g2,b2,a2"/>`; transforms apply; `fill` supplies the fallback color |

Colors interpolate in sRGB; components range from 0 to 1. Uniform alpha uses a transparency group. Varying alpha or malformed triangles fall back to ordinary paths in the per-triangle representation; invalid compact data or varying compact alpha draws nothing with a warning. Zero-area triangles are dropped; shadings are split at 32,768 triangles. Not supported in `clipPath`. The server advertises `mesh_gouraud` in `hello`. Opaque meshes work at all PDF/A levels; translucent meshes are excluded from PDF/A-1b.

</details>

<details>
<summary>SVG and XHTML as the input</summary>

Files ending in `.svg`, `.xhtml`, `.xht` or `.xml` use namespace-aware XML parsing (`xml5ever`); malformed XML is rejected, self-closing tags are honored, and internal DTD entities are not expanded. The root must be XHTML `html` or SVG `svg`.

Standalone SVG produces one marginless page sized by absolute width/height, otherwise the viewBox, otherwise 300 × 150 CSS pixels. HTML and MathML in `foreignObject` share its styles, fonts and units, but are not included in the PDF structure tree.

</details>

## CSS rules and values

| Feature | Support |
| --- | --- |
| Cascade and media queries | Specificity, importance, origins and print media queries |
| Language and direction selectors | Language and direction selectors |
| Units | `px`, `pt`, `pc`, `in`, `cm`, `mm`, `em`, `rem`, `ex`, `ch`, `ic`, `vw`, `vh`, `vi`, `vb`, `vmin`, `vmax` (relative to the page area), `%`. |
| Math functions | CSS Values 4 arithmetic, rounding, trigonometry and other math functions |
| Selectors and inheritance | selectors (`selectors` crate, with `:is()` and `:where()`), `inherit`, `initial`, `unset`. |
| Nesting | style rules and `@media` blocks inside style rules, with `&` or with relative selectors (`.a { .b { } > p { } &:hover { } }`). A declaration that follows a nested rule is cascaded after it. Not in the `style` attribute. |
| Custom properties | Custom properties and var() |
| Container style queries | `@container style(--name: value)`, with `container-name` |

<details>
<summary>Cascade and media queries</summary>

Supports specificity, `!important`, user-agent and author origins, inline styles, print media rules and media attributes. Size queries use the page size; stylesheets are reevaluated if it changes. Pointer and hover queries report no pointer. `rem` uses the root font size, also in page rules and margin boxes.

</details>

<details>
<summary>Language and direction selectors</summary>

`:lang()` supports comma-separated identifiers and strings with RFC 4647 extended filtering. `:dir(ltr)` and `:dir(rtl)` follow inherited HTML direction; `auto` uses the first strong character, excluding `script`, `style`, `bdi`, `textarea` and descendants with their own `dir`.

</details>

<details>
<summary>Math functions</summary>

Supported: `calc()`, `min()`, `max()`, `clamp()` (including `none`), `round()` (all four strategies), `mod()`, `rem()`, `sin()`, `cos()`, `tan()`, `asin()`, `acos()`, `atan()`, `atan2()`, `pow()`, `sqrt()`, `hypot()`, `log()`, `exp()`, `abs()`, `sign()`; constants `e`, `pi`, `infinity`, `-infinity`, `NaN`.

Supports nesting, variables, typed arithmetic and deferred percentages in supported numeric property values. Out-of-range values are clamped; NaN becomes zero and infinity the largest length. **Limits:** time, frequency and resolution values; division of relative lengths yielding a number outside media queries.

</details>

<details>
<summary>Custom properties</summary>

Custom properties are case-sensitive and inherited; `var()` supports fallbacks, shorthands and references to other variables. Cycles or missing values without fallback invalidate the property. Page rules, margin boxes and `@footnote` inherit root and applicable page variables. **Limits:** inline SVG styles and `content`, counter properties and `text-align` in margin boxes.

</details>

<details>
<summary>Container style queries</summary>

A rule in `@container` applies to an element if the condition is true for its container, so that one custom property can switch whole rules:

```css
@container style(--status: draft) {
  h1 { color: gray }
  h1::after { content: " (draft)" }
}
```

```html
<body style="--status: draft">
```

The container is the parent of the element (custom properties are inherited, so it does not matter which ancestor sets them), the originating element for a pseudo-element, or the closest ancestor with a name (`@container card style(--wide)`, with `container-name: card` or `container: card`). An element is never its own container: a property on `:root` is seen by the rules for `body`, but not by the ones for `:root`.

Supports `style(--name: value)`, `style(--name)` (whether the property is set), `var()` and `initial`, `inherit` and `unset` in the value, `not`, `and`, `or`, lists with commas, conditions that are only a name, and nesting in style rules, `@media` and other `@container` rules. Values are compared as they are written, case-sensitively, up to comments and the amount of white space: `1.0` is not `1`, and `calc(1px + 1px)` is not `2px`. `<svg>` elements are containers; the elements in them see the properties of the `<svg>`. **Limits:** size and scroll-state queries, properties that are not custom properties, ranges (`style(--n > 3)`) and `if()`; a condition that has one of the first three never matches, also with `not` or `or`, and is logged. `container-type` is ignored. `@page` rules in `@container` are ignored, because a page has no container.

</details>

## Layout

| Feature | Support |
| --- | --- |
| Box model | Dimensions, margins, padding, borders, radii and insets |
| Display | Block, inline, inline-block, contents, list-item, none and layout containers |
| Flexbox | Flex properties, ordering, gaps and alignment |
| Grid | Grid tracks, placement, auto-placement, gaps and alignment |
| Tables | Table layout, `border-collapse`, `border-spacing`, `caption-side` |
| Positioning | Absolute, fixed, relative and sticky; see detailed notes |
| Logical properties | Logical dimensions, margins, padding, borders and insets |
| Replaced elements | `aspect-ratio`, `object-fit`, `object-position` |
| Vertical alignment | `vertical-align` for inline boxes and table cells |
| Overflow and visibility | Overflow clipping and visibility |
| Floats beside text | `float: left/right`, `clear: left/right/both`; text wrapping around floats |

<details>
<summary>Box model</summary>

Supports `width`, `height`, min/max sizes, `box-sizing`, margins, padding, borders, radii and insets. Intrinsic sizes (`min-content`, `max-content`, `fit-content`, `stretch`) work in width/height, in the min/max properties and in `flex-basis` (which also takes `content`). In the min/max heights of tables and their rows and cells they have no effect. A `stretch` height needs a container with a definite height; as a min/max height it always leaves room for the margins of the box, even for ones that collapse with those of its container. All border styles are painted; rounded dotted, dashed, double, groove and ridge borders become solid. Rounded inset/outset retain two tones. Collapsed table borders follow CSS 2.2 conflict resolution.

</details>

<details>
<summary>Layout</summary>

- `display: contents` substitutes children and pseudo-elements for the box; the element sets no counters.
- Flex: `flex-*`, `flex-flow`, `gap`, `justify-*`, `align-*`, `place-*`, `order`. Grid: `grid-template-*`, `grid-auto-*`, `repeat()` (count, auto-fill, auto-fit), `minmax()`, `fit-content()`, `grid-column`, `grid-row`, `grid-area` (four lines, not names); absolute children can use grid areas.
- Logical sizes, margins, padding, insets and borders follow writing mode and direction; logical corner radii are unsupported.
- `aspect-ratio` includes images and blank canvas boxes (default 300 × 150 px). `object-fit: cover` and `none` clip images to the content box.
- `<object data>`, `<embed src>` and `<video poster>` show their file like `<img>` if it is an image. Without an image, `<object>` and `<video>` show their content (the fallback), and `<embed>` shows nothing.
- The static position of an absolute box in text is at the line that it is on (below it if the box is block-level), at the start of the line; an inline box is not a containing block.
- The containing block of a fixed box is the page, or the closest positioned ancestor if it is in a box with a `transform`. Fixed boxes are repeated on every page, also on blank ones, and are laid out for the content area of each page (they can be placed in the page margins with negative offsets, and are not cut off there). One without a `top` and `bottom` is at the same height on every page. In the tagged PDF they are read once, on the first page (or the one of the content around them). Counters and running texts in them do not change from page to page: use page margin boxes for page numbers. Sticky behaves as relative. Relative offsets also apply to inline boxes and formulas; percentage horizontal offsets in vertical lines count as auto.
- Table-cell vertical alignment supports top, middle and bottom, not baseline alignment across cells.
- A block with nothing but empty inline boxes in it (`<p><a id="x"></a></p>`) has no line and no height, like an empty one, and the margins around it collapse. An empty box with a margin, border or padding at its start or end makes a line. Links to a target without a line lead to the block that it is in, or to the content beside it.
- An `inline-block` is aligned with the last line in it, tables excepted, and with its bottom margin edge if it has no line or its `overflow` is hidden, scroll or auto (except for buttons and text fields). Inline tables, flex and grid containers are aligned with their first line. `baseline-source` is not supported.

</details>

<details>
<summary>Overflow and visibility</summary>

`overflow`, `overflow-x` and `overflow-y` support visible, hidden, clip, scroll and auto; scroll/auto clip without scrollbars. Clipping follows CSS Overflow 3 axis interactions, uses the rounded padding box and affects absolute descendants according to their containing block. Scroll containers have no automatic flex/grid minimum. Root/viewport clipping is ignored; fragmented boxes clip only on their first page. `visibility: hidden` retains layout and selectable/tagged invisible text; descendants may override it. `collapse` does not remove table rows or columns.

</details>

<details>
<summary>Floats beside text</summary>

`float: left/right` and `clear: left/right/both` work between blocks. Paragraph lines in the same block formatting context wrap around floats, including nested blocks; independent contexts do not. Floats can extend across multiple paragraphs. `clear` of a `<br>`, or its `clear` attribute, moves what is behind it below the floats. Inline floats are placed at the start of their paragraph rather than their source line, or on the line that starts there if they are directly behind a `<br>`. **Limits:** `shape-outside`, logical clear values; the text beside a float that is split over pages goes on after the float, on its last page; a float that cannot be split and is taller than a page overflows it; a line in the middle of a paragraph is not moved down where it has no room between two floats.

</details>

## Painting and color

| Feature | Support |
| --- | --- |
| Transforms | `transform` (2D: `translate`, `scale`, `rotate`, `skew` and their axis forms, `matrix`; applies to the box and everything inside of it) and `transform-origin`. A transform does not change the layout, does not apply to non-replaced inline boxes, and a box that is split over pages is transformed on its first page only. |
| Backgrounds | Background colors, images, gradients, positioning and blending |
| Shadows | Outer box shadows with a Gaussian blur |
| Colors | CSS Color 4 formats, wide gamut, ICC spaces, alpha and color mixing |
| CMYK | `device-cmyk()`, and the profile of the press as the output intent (`@color-profile device-cmyk`) |
| Stacking | z-index and CSS painting order |
| Opacity | Group and inline opacity |

<details>
<summary>Backgrounds</summary>

Supports color, linear/radial/conic gradients (including repeating), PNG/JPEG/SVG images and data URIs, sizing (cover/contain), position, repeat, blend mode, origin and clip (border/padding/content box), and attachment: `fixed` positions images in the content area of each page (in the whole page with its margins for `@page`; like `scroll` inside a transform), and `local` in the scrollable overflow area of a box with `overflow: hidden/auto/scroll` (each part of a box that is split over pages has its own). Rounded boxes always clip to the border box. URLs resolve relative to the stylesheet within the resource root.

**Limits:** Images paint above blended layers without blending; background SVG uses system/built-in fonts rather than document `@font-face`. Inline backgrounds cover the em box plus padding/border; horizontal spacing applies only at the ends, borders are solid, and vertical padding does not affect line height. Inline background images, percentage margins/padding and this inline painting in vertical lines are unsupported.

</details>

<details>
<summary>Shadows</summary>

`box-shadow` supports multiple outer shadows with offsets, blur, spread and color. A blurred shadow is a soft mask in the PDF: samples of the Gaussian a quarter of its standard deviation apart (an eighth in PDF/A, which does not allow interpolation), shared by all boxes with the same corners, blur and opacity of the shadow. A shadow without blur is a vector shape. Shadows follow border radii and clip outside the border box. Fragmented boxes have no shadow. Inset and text shadows are unsupported.

</details>

<details>
<summary>Colors</summary>

Supports named and hex colors, `rgb()`, `hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`, alpha and `color-mix()`.

- sRGB colors use DeviceRGB with an sRGB default color space. Display P3, Adobe RGB, ProPhoto RGB, Rec. 2020 and linear RGB use deduplicated ICC profiles. Lab/XYZ and out-of-gamut colors use D50 CIELAB or Rec. 2020 with chroma reduction where necessary.
- Wide-gamut axial/radial gradients use Rec. 2020 primaries with gamma 2.4; conic gradients are sRGB meshes. Gradient interpolation supports color spaces and hue methods, with up to 24 sampled stops per transition.
- `color-mix()` supports nested mixes, variables, percentages, premultiplied alpha and hue methods in sRGB, linear sRGB, HSL, HWB, Lab/LCH, Oklab/Oklch and XYZ (D50/D65).
- SVG uses the same color handling; wide-gamut SVG gradient stops are clipped to sRGB in PDF/A-1b. Color glyphs remain sRGB.

**Limits:** `color-mix()` cannot mix `currentcolor`, wide-gamut RGB spaces or `none`.

</details>

<details>
<summary>CMYK</summary>

```css
@color-profile device-cmyk { src: url(press.icc) }
body { color: device-cmyk(0 0 0 1) }
```

- `device-cmyk()` (the modern syntax and the one with commas) is written as DeviceCMYK with the amounts of ink of the style sheet: text in `device-cmyk(0 0 0 1)` is printed with black ink only. This includes borders, SVG images and `currentcolor` in them.
- `@color-profile device-cmyk` names the ICC profile of the press and the paper, a CMYK output profile. It becomes the output intent of the PDF (`GTS_PDFX`, or `GTS_PDFA1` with `--pdfa`), and transparency is composited in CMYK instead of RGB. Without it nothing in the PDF says what the inks look like. A CMYK image that is tagged with the same profile is written as DeviceCMYK.
- With the profile, text and vector graphics in a neutral sRGB color (`black`, `#808080`, the default text color) are printed with the black ink only, so that small text does not depend on the register of four plates. The amount of ink comes from the profile and keeps the tone of the gray, so `#808080` is more than 50 % of ink (62 % with FOGRA39); `device-cmyk(0 0 0 0.5)` is exactly 50 %. Images and color glyphs keep their colors. For a gray that is converted like every other color write it as `lab()`, and for a deeper black write the inks: `device-cmyk(0.6 0.4 0.4 1)`.
- A gradient whose colors are all `device-cmyk()`, white or fully transparent interpolates the inks, unless it has an `in <space>`.
- The draft of CSS Color 5 converts `device-cmyk()` colors before they are used in gradients and compositing. Umbruch does not, because that would turn a tint of black ink into four inks.
- Black text and lines (borders, rules, text decorations, strokes in SVG) overprint with the profile: they are printed on top of the inks below them instead of leaving a hole, so that no edge shows where the plates are not in register. That goes for opaque text and lines of the full black ink and no other ink. Everything else knocks out: backgrounds and filled shapes, which would let a picture below them through, tints and transparent black. Text in an element with `opacity` only overprints what is in the element. A black of your own such as `device-cmyk(0.01 0 0 1)` knocks out too. A viewer without a preview of overprint does not show the difference.
- Everything else (other sRGB colors, wide-gamut colors, RGB images) stays in its own space and is converted by whoever prints the file.

**Limits:** Apart from the neutral colors, Umbruch does not convert colors with the profile. Where a `device-cmyk()` color has to become RGB (PNG output, `color-mix()`, gradients with other colors, color glyphs), it uses the naive formula of CSS Color 5, which ignores the profile. Of `@color-profile`, only `src` is used, and named profiles (`@color-profile --name`) are not supported. The file has the output intent of PDF/X, but only claims to conform to it with `--pdfx 4`. No property turns overprint on or off, and there are no spot colors.

</details>

<details>
<summary>Stacking</summary>

`z-index` accepts auto and signed integers for positioned boxes and flex/grid items. Painting follows CSS 2 Appendix E, including stacking contexts, floats, atomic inline boxes and ordered flex/grid items. Table backgrounds/borders paint in tree order, with collapsed borders above table backgrounds. Paragraph text paints as a unit rather than interleaving with individual line boxes. Opacity and transforms on fragmented boxes apply only on their first page.

</details>

<details>
<summary>Opacity</summary>

`opacity` accepts numbers and percentages. Boxes below 1 paint as transparency groups; their contents are tagged (`/Stm`), and fragmented boxes are translucent only on the first page. Non-replaced inline opacity instead multiplies the alpha of text and decorations.

</details>

## Typography

| Feature | Support |
| --- | --- |
| Text | Font and text properties, spacing, decoration, white space and lists |
| OpenType features | OpenType feature settings, kerning and font variants |
| Vertical text | Vertical and sideways writing modes |

<details>
<summary>Text</summary>

Supports `font` and its longhands, `line-height`, color, alignment (including justify and `text-align-last`), `text-indent` with `hanging` and `each-line`, decoration lines/color/thickness/offset, transform, letter and word spacing, white space (normal, nowrap, pre, pre-wrap, pre-line, break-spaces), `tab-size`, hyphens, direction, unicode-bidi and list styles. `text-decoration-thickness` and `text-underline-position` can be `from-font`, which is what the first available font suggests (`under`, `left` and `right` are unsupported); image list markers are unsupported.

</details>

<details>
<summary>OpenType features</summary>

Supports `font-feature-settings`, `font-kerning` and `font-variant` (ligatures, caps, numeric, East Asian, position). CSS Fonts 4 precedence applies; `font` resets these and accepts small-caps. **Limits:** alternates, emoji, and synthesis of small caps or sub/superscripts when the font lacks them.

</details>

<details>
<summary>Variable fonts</summary>

Text uses the instance of a variable font (TrueType or CFF2 outlines, with `avar` 1 and 2, `HVAR`, `MVAR` and variable GPOS/GSUB) that its style asks for: `font-weight` sets `wght`, `font-stretch` (or `font-width`) sets `wdth`, `font-style` sets `ital` or `slnt` (`oblique` takes an angle; `italic` on a face that only slants is 14°), and `font-optical-sizing: auto` sets `opsz` to the font size in CSS pixels. The values are limited to the ranges of the `@font-face` rule, then to those of the font. `font-variation-settings` sets any axis, as a property and as an `@font-face` descriptor; the property wins over the descriptor, and both win over the automatic values, also over the optical size. PDF has no variable fonts, so every instance that is used is embedded as a font of its own, with a name such as `Inter_700wght_-10slnt`: text whose font size changes often, in a font with an `opsz` axis, makes a larger file. **Limits:** the text of SVG images and MathML formulas uses the default instance; no `font-named-instance`, `size-adjust`, or synthesis of bold or oblique styles; the optical size is only set for the fonts that `font-family` lists, not for fallback fonts.

</details>

<details>
<summary>Vertical text</summary>

Supports `vertical-rl`, `vertical-lr`, `sideways-rl`, `sideways-lr` and `text-orientation: mixed/upright/sideways`. Orthogonal flows use logical axes and UAX #50 vertical glyphs, need a definite line length and cannot split across pages: what goes over the left or right edge of the page is cut off, with a warning. **Limits:** whole-document vertical layout, paginated vertical content, RTL and left/right alignment in vertical lines, absolute boxes, tables, `text-combine-upright`, orientation overrides beyond UAX #50 and upward `sideways-lr` lines.

</details>

## Text shaping and fonts

| Feature | Support |
| --- | --- |
| Shaping and scripts | HarfBuzz, bidirectional text, script itemization and fallback |
| Line breaking | Paragraph-wide Knuth–Plass line breaking, Unicode and CJK breaks, justification, `overflow-wrap`, `word-break` and `line-break` |
| Hyphenation | Built-in dictionaries, soft hyphens, `hyphenate-character`, `hyphenate-limit-chars`, `hyphenate-limit-last` |
| Hanging punctuation | `hanging-punctuation` |
| East Asian spacing | `text-spacing-trim`, `text-autospace` |
| `@font-face` | Local and embedded font sources; WOFF/WOFF2; font selection |
| Font formats | TrueType/OpenType, PDF subsetting, system and bundled fonts |

<details>
<summary>Shaping and scripts</summary>

HarfBuzz handles shaping, kerning and ligatures, with Unicode bidi, script itemization and per-cluster font fallback in the manner of Chromium: within a script run, only the clusters the primary font cannot render (as decided by shaping, so canonically equivalent sequences the font composes stay in it) are reshaped with the next font of the fallback order, and the text around a font change is the shaping context, so Arabic letters join across it. Adjacent inline elements with matching font, size, spacing, language and features shape together even when color or decoration differs, preserving kerning and Arabic joining. Optional ligatures crossing element boundaries are disabled for the affected cluster; other crossing clusters may shape separately.

</details>

<details>
<summary>Line breaking</summary>

**Paragraphs:** Unicode and CJK line breaking, Knuth–Plass paragraph optimization, justification, soft hyphens, dictionaries, `overflow-wrap: break-word/anywhere` (also `word-wrap`), `word-break: break-all/keep-all/break-word`, and `wbr`. Overlong words break on their own line without justification; only anywhere affects min-content width.

**Hyphenation:** `hyphenate-limit-chars` controls minimum word/prefix/suffix lengths (auto: 5/2/2). `hyphenate-limit-last: none/always/column/page/spread` penalizes hyphens before paragraph, column or page breaks as appropriate; spread follows reading direction. Page breaks trade hyphen penalties against available space and paragraph looseness. In multi-column layout, spread treats each page as a spread end. `hyphenate-character` is inherited and supports `auto` (U+2010 if available in the preceding letter's font, otherwise U+002D) and custom strings, including empty and multi-character strings, for manual and automatic hyphenation. The replacement is shaped with the preceding text and measured during line breaking. `hyphenate-limit-lines` and `hyphenate-limit-zone` are unsupported.

**Line breaking strictness:** `line-break` takes `loose`, `normal`, `strict` and `anywhere`; `auto` is the same as `strict`. With `loose`, lines can also start with small kana, `ー`, iteration marks and hyphens, and in Chinese and Japanese (by `lang`) with centred punctuation such as `・` and suffixes such as `％`. `normal` only adds `〜` and `゠` in Chinese and Japanese. Between elements with different values the stricter one decides. Quotation marks such as `“ ”` are brackets between East Asian characters, as in Unicode 16: lines can break in front of the opening one and behind the closing one.

**Line feeds in the source:** a line feed (with the white space around it) becomes a space, but it is removed between Chinese, Japanese or Yi characters, also across inline elements, and next to a zero-width space. Next to full-width punctuation it is removed if the language is one of these or not known, and next to punctuation such as `“`, symbols and emoji only if `lang` says that it is one of these. Hangul and amounts of money keep the space.

**Letter spacing:** `letter-spacing` and `word-spacing` take lengths and percentages of the font size. Every character has half of the letter spacing on each side, so between elements with different values it is the average of the two, and none is left at the ends of a line. Joined scripts such as Arabic are not spaced inside of words, and invisible formatting characters and tabs have no spacing. Inline-level boxes do not have any of their own.

**Hanging punctuation:** `first`, `last`, `force-end` and `allow-end`; qualifying brackets, quotes, stops, commas and end-of-line hyphens may hang outside the measured line, including in vertical lines. One character per edge. No RTL or fractional hanging; intrinsic widths do not account for hanging, and `first` applies only to the paragraph's first line.

**Space between ideographs and other scripts:** Chinese and Japanese characters have a space of an eighth of their width next to letters and digits of other scripts (`日本のPDF`), by default, as CSS Text 4 says. `text-autospace` takes `normal`, `no-autospace`, `ideograph-alpha`, `ideograph-numeric` and `insert` (`auto` is `normal`), and `text-autospace-size` sets the width. There is none next to punctuation, spaces and line ends, none in `pre`, `code`, `kbd`, `samp` and `tt`, and none next to upright letters in vertical lines. Between elements the innermost one that contains both characters decides. The PDF has no character for the space, but programs that guess spaces from distances, such as `pdftotext`, can find one there. No `replace`, `punctuation` or `text-spacing` shorthand; not in SVG or MathML text.

**East Asian spacing:** `text-spacing-trim: normal/space-all/space-first/trim-start/trim-both/trim-all` uses OpenType `halt`/`vhal` to trim fullwidth punctuation in adjacent pairs and at appropriate line ends, including vertical lines. Fonts without the feature are unchanged. No auto, `text-spacing` shorthand, `palt`/`vpal`, Traditional Chinese-specific punctuation classes, trimming across elements or RTL.

</details>

<details>
<summary>@font-face</summary>

Supports `font-family`, `src`, `font-weight`, `font-stretch` (or `font-width`) and `font-style` (all with ranges and `auto`), and `font-variation-settings`; sources are local resource files, data URIs or installed fonts via `local()` (PostScript/family name). Format/tech hints are read; unreadable sources are skipped. TTF, OTF, first face of collections, WOFF and WOFF2 (decoded limit 128 MB). CSS Fonts 4 stretch/style/weight matching applies; later equal faces win, and declared families mask installed ones. No network fetching. **Limits:** `unicode-range`, `font-display`, metric overrides, `size-adjust`, other collection faces and local full font names.

</details>

<details>
<summary>Font formats</summary>

TrueType and OpenType (TrueType, CFF or CFF2 outlines), including collections and variable fonts, are subset into PDF. Sources: `@font-face`, system fonts (fontconfig on Linux and font directories), built-in TeX Gyre Heros/Termes/Cursor (also for Helvetica, Times and Courier), Source Code Pro, DejaVu Sans, STIX Two Math and Latin Modern Math. The default `embedded-fonts` Cargo feature adds Noto script, symbol, color emoji and CJK fonts (~11 MB); disabling defaults removes these. Add `fontconfig` on Linux if needed. The generic families are always built-in fonts, whatever the system prefers, so a document that names no font looks the same on every machine: `sans-serif` is TeX Gyre Heros, `serif` is TeX Gyre Termes, `monospace` is Source Code Pro and `math`, the family of formulas, is STIX Two Math. `system-ui`, `ui-sans-serif`, `ui-rounded`, `-apple-system` and `BlinkMacSystemFont` are `sans-serif`, `ui-serif` is `serif` and `ui-monospace` is `monospace`. A named family is looked up among the installed fonts first, and `--no-system-fonts` uses only the built-in fonts; there is a warning if reading the installed fonts took more than 100 ms.

</details>

## Generated content and counters

| Feature | Support |
| --- | --- |
| Pseudo-elements | `::before`, `::after`, `content`, generated images and quotes |
| List markers | `::marker`, `list-style-type`, `list-style-position` |
| Counters | `counter-reset`, `counter-increment`, `counter-set`, `counter()`, `counters()` |
| Counter styles | Predefined styles, `@counter-style`, `symbols()` |
| Named strings | `string-set`, `string()` in page margin boxes |
| Cross-references | `target-counter()`, `target-counters()`, `target-text()` |
| Leaders | `leader()` for tables of contents and similar entries |

<details>
<summary>Generated content</summary>

**Pseudo-elements and markers.** `::before` and `::after` (including single-colon syntax) support strings, counters, `attr()` with fallback, local/data-URI images and quote controls. They are normal styleable boxes, except on replaced or contentless elements. `::marker` and nested pseudo-element markers support color, fonts, content and item counters; outside markers are not independent boxes. The marker is beside the first line of the item, outside of its border. An item without one (it is empty, or has only an image or a rule) has it at its top, and is at least as high as the line of the marker. In vertical lines they are above the first line of the item (below it from right to left). Inside markers are inline. Image list markers, element-level `content`, `::first-line` and `::first-letter` are unsupported.

**Counters.** CSS Lists 3 scoping, reset/increment/set, signed 32-bit values, repeated names and HTML list numbering are supported. Elements without boxes do not count. Margin boxes expose only page/pages. Reversed counters and reversed lists are unsupported.

**Counter styles.** Decimal, leading-zero, Roman, alphabetic/Latin, Greek, Georgian, Armenian, Hebrew, CJK decimal/branches/stems, hiragana/katakana (including iroha), Arabic-Indic, Persian, Indic and Southeast Asian numeral systems, Mongolian and standard bullet/disclosure styles. `@counter-style` supports cyclic, numeric, alphabetic, symbolic, additive, fixed and extends; symbols, additive-symbols, negative, prefix, suffix, range, pad and fallback. Unknown styles fall back to decimal. No image symbols or formal/informal Chinese, Japanese and Korean numeral styles; `speak-as` is ignored.

**Named strings.** `string-set` accepts strings, `content(text)`, `content(first-letter)`, `content(before)`, `content(after)`, `attr()`, `counter()` and `counters()`. Document counters are the values at the element, after its own `counter-reset`, `counter-increment` and `counter-set`; `counter(page)` and `counter(pages)` are the number of the page where the element starts and the number of pages, as in the margin boxes. `content(before)` and `content(after)` are the text of the `content` of the pseudo-elements, without images and leaders. An element with `display: none` sets its strings where its box would be, on the page of the next box. Margin boxes use `string(name, first/start/last/first-except)`; `start` is the first value of the page when the element that sets it is the first element on the page (only its ancestors come before it), else the value the page starts with. The tests of named strings of web-platform-tests (`css/css-gcpm`) pass.

**Cross-references.** `target-counter()`, `target-counters()` and `target-text()` resolve local fragments from attributes, URLs or strings, including forward references. Page counters reflect the target's starting page. Text excludes hidden layout content and generated content; missing targets produce nothing and are logged as an error. Pagination repeats at most five times to stabilize page references, with a warning if it does not converge. No before/after/first-letter variants of target-text.

**Leaders.** `leader(dotted/solid/space)` or a custom string fills remaining line space with aligned whole repetitions; multiple leaders share space. Leaders are artifacts, not extracted text. No drawing in vertical text or moving following text to the next line when no repeat fits.

</details>

## Paged media

| Feature | Support |
| --- | --- |
| Page dimensions | `@page` size and margin |
| Bleed and printer's marks | `@page` `bleed` and `marks` |
| Page selection | Named pages, `:first`, `:left`, `:right`, `:blank`, `:nth()` and page groups |
| Headers and footers | Six page margin boxes; generated content and page counters |
| Page numbering | `counter(page)`, `counter(pages)`, page counter reset, increment and set |
| Fragmentation | Page and column breaks, widows, orphans and looseness |
| Page floats | Top/bottom floats on pages and in columns |
| Multi-column layout | Multi-column layout, balancing and fragmentation |

<details>
<summary>Pages (@page)</summary>

- `@page` supports size, margin (percentages of the width of the page at the left and right, and of its height at the top and bottom), named pages, selector lists, first/left/right/blank and nth selectors. Blank pages arise from forced side breaks; blank selectors affect margin boxes, not dimensions.
- Pages inherit from the root element (`html`, not `body`), and their margin boxes and footnote areas inherit from the page: `html { font-family: serif }` and `@page { color: gray }` apply to the headers and footers, and `em` in `@page` is the font size of the page.
- Six header/footer margin boxes support generated text and page/pages counters in all supported counter styles. Left/center/right boxes share width according to CSS Paged Media 3; text wraps at spaces.
- Page counters reset, increment (default 1), then set. Element-level page resets and changing the total pages counter are unsupported.
- The `page` of the first and the last box in a box decides the page that the box starts and ends on, and a page break is forced where these names differ. `page` does nothing on floats, positioned boxes, flex and grid items and the boxes in table cells and columns.
- A named element with a forced page break creates a page group. `:nth(An+B)` counts document pages; `:nth(An+B of name)` counts within the innermost matching group. Inherited names do not create groups. Specificity matches first. Only `:nth(1 of name)` affects size/margin; other nth rules affect margin boxes, page counters and labels. First always denotes the first document page, not the first group page.
- PDF page labels support decimal, Roman and alphabetic numbering; other styles fall back to decimal.

</details>

<details>
<summary>Bleed and printer's marks</summary>

```css
@page { size: A5; bleed: 3mm; marks: crop cross }
```

- `size` is the finished page (the trim box of the PDF). `bleed` is painted around it (the bleed box): the backgrounds of `@page` and of the canvas cover it, and boxes that are placed beyond the edge of the page (`position: absolute; left: -3mm`) are cut off at its end. `auto` is 6pt with crop marks and otherwise nothing.
- `marks: crop` paints lines at the corners and `cross` registration marks at the middle of every edge, outside of the bleed and at least 6pt from the page, in the color of all inks (`/Separation /All`). The sheet (the media box) is larger by the room for them.
- Both can differ between pages (`@page :first`, named pages). The origin of the coordinates stays in the corner of the trim box, so the media box starts at negative coordinates.
- A background image is positioned and sized in the page and repeats into the bleed. An image that should cover both needs a box of its own that is as large.
- PNG output shows the page without bleed and marks, and `--crop` ignores both.

**Limits:** `bleed` is one length for all sides, and a negative one is none. There are no color bars or page information.

</details>

<details>
<summary>Fragmentation</summary>

Supports `break-before/after/inside` (auto, avoid, avoid-page, avoid-column, page, column, left, right, recto, verso), legacy `page-break-*`, orphans, widows and the Umbruch `looseness` extension, which permits alternative paragraph line counts for better page fit. Tables and preformatted blocks can split across pages.

A box with a `height`, `min-height`, `max-height` or `aspect-ratio` splits across pages and columns too, and its parts are together as high as that. Content that is higher than its box goes on on the next pages, beside what follows the box. A box that is at most half as high as the page, a box with nothing in it, a scroll container with a `height` (`overflow: hidden`, `auto`, `scroll`) and a box with `contain: size` or `strict` stay whole if a page has room for them. (`contain` does nothing else.) **Limits:** if the content of a box ends on a later page than the box, what follows the box waits for its end; `page` does nothing in a box with a `height`, unless it is the only box in the body; `inline-block` boxes, absolutely positioned boxes, table captions and boxes with a height behind a float in the same formatting context (without a `clear: both` in between) are not split.

</details>

<details>
<summary>Page floats</summary>

`float: top/bottom` moves blocks to page or column edges, preserving order; floats occupy at most 70% of a shared page, otherwise move to later pages or float-only pages. In multicolumn layout, `float-reference: page` makes a full-page-width float placed on the next page. Floats inside paragraphs, tables, flex and grid containers are unsupported.

</details>

<details>
<summary>Multi-column layout</summary>

Supports `column-count`, `column-width`, `columns`, gaps (`normal` = 1em), column rules and `column-fill: balance/balance-all/auto`. Columns respect avoid breaks, widows/orphans and forced column/page breaks; page fragments fill in order, with the final fragment balanced by default. A footnote (`float: footnote`) called for in a column is at the bottom of that column; `float-reference: page` on the note puts it in the footnote area of the page, under all columns. The area of a column has the style of `@footnote` in the `@page` rules without a selector. Fixed heights balance within the box; fragment borders, padding, backgrounds and links are retained. Tables (with repeated header and footer rows), grids, flex containers and multicolumn containers in columns split over the columns as they do over pages, at any depth. A container with a `height`, `min-height` or `max-height` is split over pages, and its parts are together as high as that. **Limits:** a multicolumn container with a `height` that ends on the page puts the columns that have no room below its last column, a multicolumn container with column floats in the columns of another one that has some (not split), `column-span: all` (a container with spanners is split over pages, and so are the spanners, but one that has a height is not split; a box that a spanner cuts restarts its background image or gradient in each part; a spanner in a box with `min-height` stays in its column in a container that is split; `filter` and `contain` do not stop a spanner), non-solid rules (painted solid), absolute descendants positioned by the container, vertical writing modes.

</details>

## Fragmentation of tables and containers

| Feature | Support |
| --- | --- |
| Tables across pages | a table is split between its rows, and in the rows: the cells go on beside each other, each with its own breaks. Rows that a cell spans (`rowspan`) are split like the others: the cell goes on beside them. A row that is at most half as high as the page is kept whole, and so are the rows that a cell spans if they are together at most as high as that. The header rows (the first `thead`) are repeated at the top of every page that goes on inside of the table. The footer rows (the first `tfoot`) are repeated directly behind the last row of every page that ends inside of the table. The repeated rows have everything that is in them; in a tagged PDF they are artifacts, whose links work. Header or footer rows that are higher than a quarter of the page are not repeated. |
| Grids and flex containers across pages | a grid or a flex container is split between its rows, lines or items, and in the items: the ones beside each other go on beside each other, each with its own breaks. A line that is at most half as high as the page is kept whole. |

<details>
<summary>Tables across pages</summary>

What is in a cell is split as it is outside of one: paragraphs (`orphans`, `widows`), blocks, lists, nested tables with their repeated header and footer rows, grids, flex containers, multicolumn containers, and floats beside the text. Forced breaks, `avoid` and footnotes work in cells. A forced break ends the page for its cell, and the other cells fill it. The content of a row that is split starts at the top of its cells, whatever their `vertical-align` is. The parts of a row with a `height` are together as high as that. **Limits:** header and footer rows and cells with a turned text are not split, and a `height` in percent of the cell is `auto` in a cell that is split.

</details>

<details>
<summary>Grids and flex containers across pages</summary>

What is in an item is split as it is outside of one: paragraphs (`orphans`, `widows`), blocks, lists, tables with their repeated header and footer rows, nested grids and flex containers, multicolumn containers, and floats beside the text. Forced breaks, `avoid` and footnotes work in items. A forced break inside an item ends the page for this item, and the ones beside it fill the page; `break-before` and `break-after` of an item are breaks of its whole line. Lines that an item spans are split together. Gaps and margins are omitted at a page break that is not forced. An item that is stretched is as high as its line on every page, and one with a `height` is split like any other box that has one. A container with a `height` keeps it, and aligns its items in it. An item can go on on a page of another width. **Limits:** `inline-flex`, `inline-grid`, a grid or flex container that is the root element, and vertical or turned items are not split; an item that spans lines is split, but the space that it adds to them stays where the layout of the whole container has it.

</details>

## MathML

| Feature | Support |
| --- | --- |
| Rendering | Presentation MathML; OpenType MATH layout via [formel](https://crates.io/crates/formel) |
| Elements | Fractions, roots, scripts, operators, enclosures, spacing, semantics and tables |
| Formula display | Inline and block; `math-style`, `math-depth`, `math-shift` |
| Line breaking | Inline formulas break after relations and binary operators where the paragraph has no good break; see details |
| Accessibility | Selectable text and Formula tags; alternative text from alttext or TeX annotations |
| Tables | `columnalign` and cell-level `justify-items`; see details for precedence |

<details>
<summary>MathML elements and behavior</summary>

Supported elements: `math`, `mrow`, `mfrac`, `msqrt`, `mroot`, `msub`, `msup`, `msubsup`, `munder`, `mover`, `munderover`, `mmultiscripts`, `mi`, `mn`, `mo`, `mtext`, `ms`, `mspace`, `mpadded`, `menclose`, `mphantom`, `mstyle`, `merror`, `semantics`, `mtable`, `mtr`, `mtd`. Table alignment uses cell `columnalign` first, then cell `justify-items: start/end/center`, then row/table `columnalign`; cell `text-align` is ignored.

An inline formula can continue on the next line (or page) after a relation such as `=` or a binary operator such as `+` of its outermost row, not inside of brackets, fractions, scripts or roots. The penalties are those of plain TeX (500 after a relation, 700 after a binary operator), so text is rather broken elsewhere. The space behind the operator is dropped at the break; the spaces in a formula are not stretched by justification. `white-space: nowrap` keeps a formula on one line, and `linebreak` on an `mo` forbids a break (`nobreak`), changes its penalty (`goodbreak`, `badbreak`) or forces it (`newline`). The breaks do not count for the min-content width, so they do not make table columns narrower. Formulas stay whole in vertical and right-to-left text (unless the `math` element has `dir="ltr"`), with padding or a border, with a background on a group around the row, and with a `|` or an unbalanced bracket in the row.

</details>

## PDF output

| Feature | Support |
| --- | --- |
| Format | PDF 1.7, 2.0 with `--pdf-version 2.0`, or PDF/X-4 (PDF 1.6) with `--pdfx 4`; Flate compression |
| Accessibility | Tagged PDF, structure tree, PDF/UA-1 identifier (PDF/UA-2 with `--pdfua 2`) and tagged tables of contents |
| Metadata | HTML, Dublin Core and `citation_*` metadata as XMP |
| Navigation | Bookmarks, page labels, named destinations and links |
| Text | ToUnicode, ActualText and embedded font subsets |
| Graphics | Clipping, gradients, blended backgrounds and transparency groups |
| Conformance | PDF/UA-1, PDF/UA-2 and PDF/A gallery validation with veraPDF (which has none for PDF/X); see limitations below |

<details>
<summary>PDF structure, metadata and navigation</summary>

- The `<title>`, `lang` and `<meta name>` elements of the head are written to XMP, and to the document information dictionary as far as it has entries for them:
  - `author`, `description`, `keywords`, `generator` and `date`.
  - Dublin Core as `dc.*` or `dcterms.*`: `title`, `creator`, `description`, `subject`, `language`, `date`, `publisher`, `contributor`, `rights`, `identifier`, `source`, `relation`, `type`, and `dcterms.issued`. Pandoc writes its `date` as `dcterms.date`.
  - The names that Google Scholar reads: `citation_title`, `citation_author`, `citation_publication_date` (or `citation_date`), `citation_publisher`, and, as PRISM properties, `citation_doi`, `citation_journal_title` (or `citation_conference_title`, `citation_inbook_title`), `citation_issn`, `citation_isbn`, `citation_volume`, `citation_issue`, `citation_firstpage` and `citation_lastpage`.
  - If several names are for the same property, the HTML name wins over Dublin Core and that over `citation_*`; keywords and languages are collected from all. Titles, descriptions and rights can have translations: `<meta name="dc.title" lang="de" content="…">`.
- The dates of the document are about the work (`dc:date`), and keep their precision: `2020-06` stays a month. The dates of creation and modification of the PDF are the time at which it is written, in UTC. The environment variable [`SOURCE_DATE_EPOCH`](https://reproducible-builds.org/specs/source-date-epoch/) sets another time: with a fixed one, the same document always gives the same bytes. (Without it, the dates differ between runs, and so does the file identifier, which is derived from the content.)
- Bookmarks use `bookmark-level` (default headings and ARIA headings with levels), `bookmark-label` (strings, content, attr) and `bookmark-state`. Hidden layout elements are omitted; the outline opens when bookmarks exist.
- `-umbruch-page-label` accepts auto (infer style from a single page counter in headers/footers), none (decimal), or a prefix and counter such as `"A-" counter(page, upper-roman)`. Named destinations use HTML IDs.
- With `--pdf-version 2.0`, internal links, footnote calls, bookmarks and named destinations of a tagged file are structure destinations: next to the point on the page (`/D`) they have the structure element that they lead to (`/SD`). An element without a structure element of its own (`span`, `i`) leads to the one that has its text, an empty one to what follows it.
- The structure tree includes headings, paragraphs, lists, tables, links, figures, formulas and TOCs. `role="doc-toc"` creates TOC/TOCI tags, nested TOCs, Reference/Link tags and item labels. Non-list block entries are supported. Leaders are artifacts; target page numbers are item text.
- In a tagged file of PDF 2.0 the structure follows the containment rules of ISO/TS 32005, which HTML does not: an `article` in an `article` makes the outer one a `Sect`, a `div` in a heading is not an element of its own, a `blockquote` in a cell a `Div`, a list directly in a list gets an item, the heading of a table of contents is next to it, short table rows get empty cells. Footnotes and endnotes are `FENote`s that refer to their calls and are referred to by them, entries of a table of contents and links in the text refer to their target (`/Ref`), `role="note"` is an `Aside`, headings above level 6 are `H7`.
- A line that breaks at white space ends in a space glyph behind its end, so that the words on both sides stay apart for a reader that follows the structure. For a `<br>` or a preserved new line, blank lines included, the glyph stands for a new line (`/ActualText`).
- With `--pdf-version 2.0`, `em` and `strong` are `Em` and `Strong`, and `sub` and `sup` a `Span` with the attribute `TextPosition` (also by their ARIA roles). PDF 1.7 has no elements for them, so their text belongs to the element around them. `i` and `b` say nothing about the meaning and are not in the structure.
- A link in the text to an element of the document is a `Reference` that holds the `Link`: a citation, "Section 2", the call of a footnote. `role="doc-backlink"` marks a link that only leads back, which stays a `Link`.
- The body of a footnote is a `Note` with an `ID` in PDF 1.7 (an `FENote` in 2.0), after the `Reference` of its call. The target of a link with `role="doc-noteref"` is such a note as well, and so is an element with `role="doc-footnote"` or `doc-endnote`. If it is an item of a list, the note is in the `LBody` of the item. Notes in an element with `role="doc-endnotes"` have the `NoteType` `Endnote` in PDF 2.0.
- What a link with `role="doc-biblioref"` leads to is a `BibEntry`, if it is an item of a list, a paragraph or a `div`. PDF 2.0 allows no formulas, lists or tables directly in one, so an entry that has them there is not a `BibEntry` in that version.
- The description of a link (`/Contents`) is its `aria-label`, for `role="doc-biblioref"` the text of the entry, or its own text.
- Images are the content of a `Figure` with the `alt` (for `<svg>` the `aria-label` or `<title>`); an empty `alt`, `role="none"` or `aria-hidden` makes one an artifact. An image without a text alternative keeps the file from conforming to PDF/UA, which is a warning in PDF 1.7.
- `--pdfua 2` (PDF 2.0) claims PDF/UA-2 and refuses a document that cannot conform, with the reasons: no `lang` or `<title>`, an image without a text alternative, an entry of a table of contents without a link into the document, links in `aria-hidden`, characters of the private use area or without a glyph. It cannot know whether a text alternative is a good one or the reading order makes sense.
- Formulas have a text alternative (`alttext`, a TeX annotation, or a linear form of the MathML). With `--pdf-version 2.0` the MathML itself is attached to the `Formula` element as an associated file (`/AF`, relationship `Supplement`). It is taken from the document, without what only means something there: `class`, `style`, event handlers, hidden elements; HTML in a token becomes text and an image its `alt`. The MathML elements are not structure elements of their own. The modification date of the file is that of the PDF.

</details>

### Conformance

The gallery is checked with [veraPDF](https://verapdf.org) for PDF/UA-1, all `--pdfa` levels (PDF/A-1b excludes transparent documents) and, for the documents that have what it needs, PDF/UA-2. The `cv` example fails PDF/UA-1 because sidebar headings precede its `h1`. Automated validation does not establish correct reading order or compliance for arbitrary documents. Run `tests/it/conformance.rs` with `VERAPDF_LIB` pointing to the veraPDF JAR directory (download via `tools/fetch_verapdf.sh DIR`).

## Not supported

| Feature | Support |
| --- | --- |
| Images | animated GIF and WebP (only the first frame is drawn), AVIF, HEIC, JPEG XL, BMP, TIFF and ICO. The image loader supports JPEG, PNG, GIF, WebP and SVG. |
| CSS | `@supports`, `@layer`, `text-shadow`, inset `box-shadow`, `outline`, and the `lh` and `rlh` units. |
| Interactivity | JavaScript and interactive forms. Form controls are rendered as static content. |
