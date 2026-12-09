// Copyright 2018 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

/*!
`usvg` (micro SVG) is an [SVG] parser that tries to solve most of SVG complexity.

SVG is notoriously hard to parse. `usvg` presents a layer between an XML library and
a potential SVG rendering library. It will parse an input SVG into a strongly-typed tree structure
were all the elements, attributes, references and other SVG features are already resolved
and presented in the simplest way possible.
So a caller doesn't have to worry about most of the issues related to SVG parsing
and can focus just on the rendering part.

## Features

- All supported attributes are resolved.
  No need to worry about inheritable, implicit and default attributes
- CSS will be applied
- Only simple paths
  - Basic shapes (like `rect` and `circle`) will be converted into paths
  - Paths contain only absolute *MoveTo*, *LineTo*, *QuadTo*, *CurveTo* and *ClosePath* segments.
    ArcTo, implicit and relative segments will be converted
- `use` will be resolved and replaced with the reference content
- Nested `svg` will be resolved
- Invalid, malformed elements will be removed
- Relative length units (mm, em, etc.) will be converted into pixels/points
- External images will be loaded
- Internal, base64 images will be decoded
- All references (like `#elem` and `url(#elem)`) will be resolved
- `switch` will be resolved
- Text elements, which are probably the hardest part of SVG, will be completely resolved.
  This includes all the attributes resolving, whitespaces preprocessing (`xml:space`),
  text chunks and spans resolving
- Markers will be converted into regular elements. No need to place them manually
- All filters are supported. Including filter functions, like `filter="contrast(50%)"`
- Recursive elements will be detected and removed
- `objectBoundingBox` will be replaced with `userSpaceOnUse`

## Limitations

- Unsupported SVG features will be ignored
- CSS support is minimal
- Only [static](http://www.w3.org/TR/SVG11/feature#SVG-static) SVG features,
  e.g. no `a`, `view`, `cursor`, `script`, no events and no animations

[SVG]: https://en.wikipedia.org/wiki/Scalable_Vector_Graphics
*/

// The fork was written as a crate of its own, where `crate::` meant its root. Inside the engine it
// is a module, so the names the fork's files refer to through the crate root are imported here and
// are in scope throughout the module: `crate::Options`, `crate::text::cache`, `crate::xml`, the
// helpers of `tree::geom` and of `parser`, and the types the engine itself names as `usvg::X`.
#[allow(unused_imports)]
mod glue {
    pub(crate) use crate::usvg::parser::paint_server;
    pub(crate) use crate::usvg::parser::svgtree;
    pub(crate) use crate::usvg::parser::units;
    pub(crate) use crate::usvg::parser::{AId, EId, OptionLog, f32_bound};
    pub(crate) use crate::usvg::text::cache;
    pub(crate) use crate::usvg::tree::geom;
    pub(crate) use crate::usvg::tree::geom::{aligned_pos, is_valid_length_absolute};
    pub(crate) use crate::usvg::xml;
    pub(crate) use crate::usvg::{
        AlignedPos, Align, ApproxEqUlps, BBox, BlendMode, Cache, ClipPath, Color, ColorParser,
        Fill, Font, FontOpticalSizing, FontResolver, FontStretch, FontStyle, FontVariation,
        ForeignObject, GlyphId, GouraudMesh, Group, ImageHrefDataResolverFn, ImageHrefResolver,
        ImageHrefStringResolverFn, ImageRendering, IsValidLength, LineCap, LineJoin, Mask,
        MaskType, Node, NonEmptyString, NonZeroF32, NonZeroRect, Opacity, Options, Paint,
        PaintOrder, Path, Pattern, Rect, ShapeRendering, Size, SpreadMethod, Stroke, Text,
        TextRendering, TextShaper, Transform, Units, ViewBox, WideColor, WideSpace,
    };
}
#[allow(unused_imports)]
pub(crate) use glue::*;

mod parser;
pub mod xml;
mod text;
mod tree;

pub use parser::*;
pub use text::*;
pub use tree::*;

pub use roxmltree;
