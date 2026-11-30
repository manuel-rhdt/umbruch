//! Paint laid-out document pages into an AnyRender scene.

use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;
use std::sync::Arc;

use anyrender::{AntiAliasing, Glyph, PaintScene};
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Stroke, Vec2};
use peniko::{
    Blob, Color, ColorStop, Fill, FontData, Gradient, ImageAlphaType, ImageBrush, ImageData,
    ImageFormat, InterpolationAlphaSpace, Mix,
};

mod glyph;

use crate::display_list::text::{PositionedGlyph, PositionedGlyphRuns};
use crate::display_list::{
    BlendGroup, ColorGlyphItem, DisplayItem, PathSegment, PrintPage, Rect as PageRect, Subscene,
};
use crate::engine::{Error, Result};
use crate::image::LoadedImage;
use crate::layout::FontMap;
use crate::layout::components::Paragraph;
use crate::style::properties::computed::PaintColor;
use crate::style::properties::gradient::{Geometry, Resolved};
use crate::style::properties::specified::BlendMode as CssBlendMode;

// An RGBA image at this limit uses 64 MiB before allocating renderer buffers.
pub(crate) const MAX_PIXELS: u64 = 16 * 1024 * 1024;

/// Append a page to a scene. Pass the font map from the page's `PrintPages`.
///
/// Page coordinates are CSS pixels with the origin at the top left. The transform
/// maps those coordinates into the scene. Existing scene content is preserved.
///
/// Returns an error if decoding an image fails or if the display list has unbalanced
/// graphics state. Commands already appended to the scene are retained.
pub fn paint_page(
    page: &PrintPage,
    scene: &mut impl PaintScene,
    fonts: &FontMap,
    transform: Affine,
) -> Result<()> {
    let mut painter = Painter {
        scene,
        fonts,
        font_data: HashMap::new(),
        glyphs: Vec::new(),
        images: HashMap::new(),
        unsupported: BTreeSet::new(),
    };
    painter.paint(page.display_list.items(), transform)?;
    for item in painter.unsupported {
        log::warn!("AnyRender output skipped {item}");
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PaintState {
    transform: Affine,
    fill: PaintColor,
    stroke: PaintColor,
    clips: usize,
}

struct Painter<'a, S> {
    scene: &'a mut S,
    fonts: &'a FontMap,
    font_data: HashMap<String, FontData>,
    glyphs: Vec<PositionedGlyph>,
    images: HashMap<*const LoadedImage, ImageBrush>,
    unsupported: BTreeSet<&'static str>,
}

impl<S: PaintScene> Painter<'_, S> {
    fn paint<'a>(
        &mut self,
        items: impl Iterator<Item = &'a DisplayItem>,
        transform: Affine,
    ) -> Result<()> {
        let mut state = PaintState {
            transform,
            fill: PaintColor::srgb(0, 0, 0, 255),
            stroke: PaintColor::srgb(0, 0, 0, 255),
            clips: 0,
        };
        let mut saved = Vec::new();

        let result = (|| {
            let mut items = items.peekable();
            while let Some(item) = items.next() {
                match item {
                    DisplayItem::Push => saved.push((state, false)),
                    DisplayItem::Pop | DisplayItem::EndGroup => {
                        let group = matches!(item, DisplayItem::EndGroup);
                        let Some(&(previous, saved_group)) = saved.last() else {
                            return Err(Error::Render("unmatched display-list restore".into()));
                        };
                        if group != saved_group {
                            return Err(Error::Render("mismatched display-list restore".into()));
                        }
                        saved.pop();
                        for _ in previous.clips..state.clips {
                            self.scene.pop_layer();
                        }
                        if group {
                            self.scene.pop_layer();
                        }
                        state = previous;
                    }
                    DisplayItem::Translate(x, y) => {
                        state.transform *= Affine::translate((f64::from(x.0), f64::from(y.0)));
                    }
                    DisplayItem::Transform(matrix) => {
                        state.transform *= Affine::new(matrix.map(f64::from));
                    }
                    DisplayItem::Color(fill) => state.fill = *fill,
                    DisplayItem::StrokeColor(stroke) => state.stroke = *stroke,
                    DisplayItem::FilledRect(bounds) => {
                        self.scene.fill(
                            Fill::NonZero,
                            state.transform,
                            color(state.fill),
                            None,
                            &rect(*bounds),
                            AntiAliasing::Enabled,
                        );
                    }
                    DisplayItem::FillPath { path, even_odd } => {
                        self.scene.fill(
                            fill_rule(*even_odd),
                            state.transform,
                            color(state.fill),
                            None,
                            &bezier(path),
                            AntiAliasing::Enabled,
                        );
                    }
                    DisplayItem::ClipPath { path, even_odd } => {
                        self.scene.push_clip_layer(
                            fill_rule(*even_odd),
                            state.transform,
                            &bezier(path),
                        );
                        state.clips += 1;
                    }
                    DisplayItem::StrokePath { path, style } => {
                        let cap = match style.cap {
                            usvg::LineCap::Butt => Cap::Butt,
                            usvg::LineCap::Round => Cap::Round,
                            usvg::LineCap::Square => Cap::Square,
                        };
                        let join = match style.join {
                            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter,
                            usvg::LineJoin::Round => Join::Round,
                            usvg::LineJoin::Bevel => Join::Bevel,
                        };
                        let stroke = Stroke {
                            start_cap: cap,
                            end_cap: cap,
                            join,
                            miter_limit: f64::from(style.miter_limit),
                            ..Stroke::new(f64::from(style.width.0))
                        };
                        self.scene.stroke(
                            &stroke,
                            state.transform,
                            color(state.stroke),
                            None,
                            &bezier(path),
                            AntiAliasing::Enabled,
                        );
                    }
                    DisplayItem::LineString { points, line_width } => {
                        if let Some((first, rest)) = points.split_first() {
                            let mut path = BezPath::new();
                            path.move_to(point(*first));
                            for next in rest {
                                path.line_to(point(*next));
                            }
                            self.scene.stroke(
                                &Stroke::new(f64::from(line_width.0)),
                                state.transform,
                                color(state.stroke),
                                None,
                                &path,
                                AntiAliasing::Enabled,
                            );
                        }
                    }
                    DisplayItem::BeginGroup { opacity, bbox } => {
                        saved.push((state, true));
                        self.scene.push_layer(
                            Fill::NonZero,
                            Mix::Normal,
                            *opacity,
                            state.transform,
                            &rect(*bbox),
                            None,
                            None,
                        );
                    }
                    DisplayItem::Paragraph(paragraph) => {
                        let mut overlays = Vec::new();
                        while let Some(DisplayItem::ColorGlyph(glyph)) = items.peek() {
                            overlays.push(glyph.as_ref());
                            items.next();
                        }
                        self.paragraph(paragraph, &mut state, &overlays)?;
                        for glyph in overlays {
                            self.color_glyph(glyph, state.transform)?;
                        }
                    }
                    DisplayItem::ColorGlyph(glyph) => self.color_glyph(glyph, state.transform)?,
                    DisplayItem::Image { rect, image } => {
                        self.image(*rect, image, state.transform)?
                    }
                    DisplayItem::DrawSubscene {
                        scene,
                        transform,
                        clip,
                    } => self.subscene(scene, *transform, *clip, state.transform)?,
                    DisplayItem::Gradient(gradient) => self.gradient(gradient, state.transform),
                    DisplayItem::BlendGroup(group) => self.blend_group(group, state.transform),
                }
            }
            if !saved.is_empty() {
                return Err(Error::Render("unclosed display-list graphics state".into()));
            }
            Ok(())
        })();
        // Restore the caller's layer stack even if painting stopped at an invalid image.
        let groups = saved.iter().filter(|(_, group)| *group).count();
        for _ in 0..state.clips + groups {
            self.scene.pop_layer();
        }
        result
    }

    fn paragraph(
        &mut self,
        paragraph: &Paragraph,
        state: &mut PaintState,
        overlays: &[&ColorGlyphItem],
    ) -> Result<()> {
        let mut runs = PositionedGlyphRuns::new(paragraph, self.fonts, state.fill);
        let mut outlines = Vec::new();
        while let Some(run) = runs.next_run(&mut self.glyphs) {
            let run_transform = Affine::new(run.transform);
            let transform = state.transform * run_transform;
            let foreground = color(run.color);
            let bitmaps = run
                .font
                .face
                .bitmap_strikes_with(read_fonts::model::glyph::GlyphSourceOrder::COLOR_BITMAPS);
            outlines.clear();
            for positioned in run.glyphs {
                let glyph = Glyph {
                    id: positioned.id.0,
                    x: positioned.x.0,
                    y: positioned.y.0,
                };
                let origin = Point::new(f64::from(glyph.x), f64::from(glyph.y));
                let placement = transform * Affine::translate(origin.to_vec2());
                let id = read_fonts::types::GlyphId::new(glyph.id);
                if run.font.is_color_glyph(positioned.id) {
                    // Layout retains the text glyph in the run for PDF semantics and also
                    // emits an overlay for its paint. Use the overlay at matching positions.
                    let page_origin = run_transform * origin;
                    if overlays.iter().any(|item| {
                        item.font == run.font_name
                            && item.glyph == positioned.id
                            && item.size == run.font_size
                            && point(item.origin).distance(page_origin) < 0.01
                    }) || glyph::colr(
                        self.scene,
                        run.font,
                        id,
                        run.font_size.0,
                        foreground,
                        placement,
                    ) {
                        continue;
                    }
                }
                if let Some(bitmap) = bitmaps.select_bitmap(id, Some(run.font_size.0)) {
                    if glyph::bitmap(self.scene, run.font, bitmap, run.font_size.0, placement)? {
                        continue;
                    }
                }
                outlines.push(glyph);
            }
            if !outlines.is_empty() {
                let data = self
                    .font_data
                    .entry(run.font_name.to_owned())
                    .or_insert_with(|| {
                        FontData::new(Blob::new(run.font.data.clone()), run.font.index)
                    });
                self.scene.draw_glyphs(
                    data,
                    run.font_size.0,
                    false,
                    &[],
                    Vec2::ZERO,
                    Fill::NonZero,
                    foreground,
                    1.0,
                    transform,
                    None,
                    outlines.iter().copied(),
                    AntiAliasing::Enabled,
                );
            }
        }
        if runs.saw_word_spacing() {
            self.unsupported.insert("text word-spacing operators");
        }
        state.fill = runs.color();
        Ok(())
    }

    fn color_glyph(&mut self, item: &ColorGlyphItem, transform: Affine) -> Result<()> {
        let Some(font) = self.fonts.get(&item.font) else {
            return Ok(());
        };
        let id = read_fonts::types::GlyphId::new(item.glyph.0);
        let transform = transform * Affine::translate(point(item.origin).to_vec2());
        if !glyph::colr(
            self.scene,
            font,
            id,
            item.size.0,
            color(item.color),
            transform,
        ) {
            let bitmaps = font
                .face
                .bitmap_strikes_with(read_fonts::model::glyph::GlyphSourceOrder::COLOR_BITMAPS);
            if let Some(bitmap) = bitmaps.select_bitmap(id, Some(item.size.0)) {
                glyph::bitmap(self.scene, font, bitmap, item.size.0, transform)?;
            }
        }
        Ok(())
    }

    fn gradient(&mut self, gradient: &Resolved, to_device: Affine) {
        if gradient.tiling.is_some() {
            self.unsupported.insert("tiled gradient backgrounds");
            return;
        }
        let point = |(x, y): (f32, f32)| Point::new(f64::from(x), f64::from(y));
        let (mut brush, transform) = match gradient.geometry {
            Geometry::Linear { start, end } => (
                Gradient::new_linear(point(start), point(end)),
                Affine::IDENTITY,
            ),
            Geometry::Radial { center, radius } => (
                Gradient::new_radial(Point::ORIGIN, 1.0),
                Affine::translate(point(center).to_vec2())
                    * Affine::scale_non_uniform(f64::from(radius.0), f64::from(radius.1)),
            ),
            Geometry::Conic { center, from, .. } => (
                Gradient::new_sweep(Point::ORIGIN, 0.0, std::f32::consts::TAU),
                // CSS starts at the top, while a Vello sweep starts on the positive x axis.
                Affine::translate(point(center).to_vec2())
                    * Affine::rotate(f64::from(from).to_radians() - std::f64::consts::FRAC_PI_2),
            ),
        };
        brush.stops.extend(gradient.stops.iter().map(|stop| {
            ColorStop::from((
                stop.offset,
                Color::new(stop.color.map(|c| c.clamp(0.0, 1.0))),
            ))
        }));
        // CSS interpolation has already been converted into stops for a straight sRGB ramp.
        let brush = brush.with_interpolation_alpha_space(InterpolationAlphaSpace::Unpremultiplied);
        let area = gradient.paint;
        let mut bounds = Rect::new(
            f64::from(area.x),
            f64::from(area.y),
            f64::from(area.x + area.width),
            f64::from(area.y + area.height),
        );
        if !gradient.clip {
            // Give the clip path sole responsibility for antialiasing the outline.
            let [a, b, c, d, ..] = to_device.inverse().as_coeffs();
            let padded = bounds.inflate(a.abs() + c.abs(), b.abs() + d.abs());
            if padded.is_finite() {
                bounds = padded;
            }
        }
        self.scene.fill(
            Fill::NonZero,
            to_device,
            &brush,
            Some(transform),
            &bounds,
            AntiAliasing::Enabled,
        );
    }

    fn image(&mut self, bounds: PageRect, image: &LoadedImage, transform: Affine) -> Result<()> {
        let raster = match image {
            LoadedImage::Raster(raster) => raster,
            LoadedImage::Svg(_) => {
                self.unsupported
                    .insert("SVG images with unsupported drawing features");
                return Ok(());
            }
        };
        if !raster.data.starts_with(b"\x89PNG\r\n\x1a\n") {
            self.unsupported.insert("JPEG images");
            return Ok(());
        }
        if u64::from(raster.width) * u64::from(raster.height) > MAX_PIXELS {
            return Err(Error::Render(
                "PNG image exceeds the raster backend's size limit".into(),
            ));
        }
        let brush = match self.images.entry(image) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(decode_png(&raster.data)?)
            }
        };
        let bounds = rect(bounds);
        let brush_transform = Affine::translate((bounds.x0, bounds.y0))
            * Affine::scale_non_uniform(
                bounds.width() / f64::from(brush.image.width),
                bounds.height() / f64::from(brush.image.height),
            );
        self.scene.fill(
            Fill::NonZero,
            transform,
            brush.as_ref(),
            Some(brush_transform),
            &bounds,
            AntiAliasing::Enabled,
        );
        Ok(())
    }

    fn blend_group(&mut self, group: &BlendGroup, transform: Affine) {
        let clip = bezier(&group.clip);
        self.scene.push_layer(
            Fill::NonZero,
            Mix::Normal,
            1.0,
            transform,
            &clip,
            None,
            None,
        );
        let bounds = rect(group.bbox);
        self.scene.fill(
            Fill::NonZero,
            transform,
            color(group.color),
            None,
            &bounds,
            AntiAliasing::Enabled,
        );
        for layer in &group.layers {
            let mode = mix(layer.blend);
            if mode != Mix::Normal {
                self.scene
                    .push_layer(Fill::NonZero, mode, 1.0, transform, &bounds, None, None);
            }
            self.gradient(&layer.gradient, transform);
            if mode != Mix::Normal {
                self.scene.pop_layer();
            }
        }
        self.scene.pop_layer();
    }

    fn subscene(
        &mut self,
        scene: &Subscene,
        transform: [f32; 6],
        clip: PageRect,
        parent: Affine,
    ) -> Result<()> {
        let to_page = parent * Affine::new(transform.map(f64::from));
        self.scene
            .push_clip_layer(Fill::NonZero, parent, &rect(clip));
        self.scene.push_clip_layer(
            Fill::NonZero,
            to_page,
            &Rect::new(
                0.0,
                0.0,
                f64::from(scene.width.0),
                f64::from(scene.height.0),
            ),
        );
        let result = self.paint(scene.drawing.items(), to_page);
        self.scene.pop_layer();
        self.scene.pop_layer();
        result
    }
}

fn color(value: PaintColor) -> Color {
    let c = value.clip_to_srgb();
    Color::from_rgba8(c.red, c.green, c.blue, c.alpha)
}

fn rect(bounds: PageRect) -> Rect {
    Rect::new(
        f64::from(bounds.x.0),
        f64::from(bounds.y.0),
        f64::from(bounds.xmax().0),
        f64::from(bounds.ymax().0),
    )
}

fn point(value: crate::display_list::Point) -> Point {
    Point::new(f64::from(value.x.0), f64::from(value.y.0))
}

fn fill_rule(even_odd: bool) -> Fill {
    if even_odd {
        Fill::EvenOdd
    } else {
        Fill::NonZero
    }
}

fn bezier(segments: &[PathSegment]) -> BezPath {
    let mut path = BezPath::new();
    for segment in segments {
        match *segment {
            PathSegment::MoveTo(p) => path.move_to(point(p)),
            PathSegment::LineTo(p) => path.line_to(point(p)),
            PathSegment::CurveTo(p1, p2, p3) => path.curve_to(point(p1), point(p2), point(p3)),
            PathSegment::Close => path.close_path(),
        }
    }
    path
}

fn decode_png(data: &[u8]) -> Result<ImageBrush> {
    let decode = || -> std::result::Result<_, png::DecodingError> {
        let mut decoder = png::Decoder::new(Cursor::new(data));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info()?;
        let info = reader.info();
        if u64::from(info.width) * u64::from(info.height) > MAX_PIXELS {
            return Err(png::DecodingError::LimitsExceeded);
        }
        let mut bytes = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or(png::DecodingError::LimitsExceeded,)?
        ];
        let frame = reader.next_frame(&mut bytes)?;
        bytes.truncate(frame.buffer_size());
        let rgba = match frame.color_type {
            png::ColorType::Rgba => bytes,
            png::ColorType::Rgb => bytes
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            png::ColorType::Grayscale => bytes.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::GrayscaleAlpha => bytes
                .chunks_exact(2)
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            png::ColorType::Indexed => unreachable!("palette expanded by PNG decoder"),
        };
        Ok(ImageBrush::new(ImageData {
            data: Blob::new(Arc::new(rgba)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: frame.width,
            height: frame.height,
        }))
    };
    decode().map_err(|error| Error::Render(format!("could not decode PNG image: {error}")))
}

fn mix(mode: CssBlendMode) -> Mix {
    match mode {
        CssBlendMode::Normal => Mix::Normal,
        CssBlendMode::Multiply => Mix::Multiply,
        CssBlendMode::Screen => Mix::Screen,
        CssBlendMode::Overlay => Mix::Overlay,
        CssBlendMode::Darken => Mix::Darken,
        CssBlendMode::Lighten => Mix::Lighten,
        CssBlendMode::ColorDodge => Mix::ColorDodge,
        CssBlendMode::ColorBurn => Mix::ColorBurn,
        CssBlendMode::HardLight => Mix::HardLight,
        CssBlendMode::SoftLight => Mix::SoftLight,
        CssBlendMode::Difference => Mix::Difference,
        CssBlendMode::Exclusion => Mix::Exclusion,
        CssBlendMode::Hue => Mix::Hue,
        CssBlendMode::Saturation => Mix::Saturation,
        CssBlendMode::Color => Mix::Color,
        CssBlendMode::Luminosity => Mix::Luminosity,
    }
}
