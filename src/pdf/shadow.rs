//! Blurred rounded rectangles (the outer `box-shadow` of a box) as soft masks.
//!
//! PDF has no blur, and nothing that a blurred rectangle can be built from exactly. But what a
//! Gaussian leaves of a shape is smooth: samples a quarter of its standard deviation apart are
//! enough to interpolate between, at any zoom. So the shadow is an image of a few thousand gray
//! levels, computed from the formula and not by blurring pixels, in the luminosity soft mask of a
//! fill with the colour of the shadow. The opacity of the shadow is in the samples: MuPDF 1.23
//! applies one that is set in the graphics state twice if there is a soft mask, too.
//!
//! Away from the corners a shadow only changes across its edge. A side that is long enough is
//! therefore cut (as with the nine slices of a `border-image`) into its two ends and one sample
//! between them that is stretched. The ends are the same for every box with the same corners and
//! blur, whatever its size, and are shared.
//!
//! Viewers move the edges of an image to whole pixels, so neighbouring images may be apart or
//! overlap by a pixel. This cannot be seen here: all of them are opaque in the mask, a stretched
//! one goes on below its neighbours, where it has the same values, and the images along a side
//! have the same extent across it, so that they all move by the same amount.

use std::collections::HashMap;
use std::io::Error;

use lemon_pdf::content::Matrix;
use lemon_pdf::form::{FormReference, TransparencyGroup};
use lemon_pdf::graphics_state::{ExtGState, SoftMask};
use lemon_pdf::image::{ColorSpace, Image, ImageXObject};
use lemon_pdf::object::IndirectReference;
use lemon_pdf::{DocumentContext, Pt};

use super::PageContext;
use crate::display_list::{BlurredRect, Rect};
use crate::style::properties::computed::PixelLength;

/// The samples are not closer than this (in CSS pixels), however small the blur is.
const MIN_PITCH: f64 = 0.25;
/// The most samples of an image along an axis.
const MAX_SAMPLES: usize = 2048;

/// Which part of an axis of a shadow an image has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    /// All of a side that is too short to be cut.
    Whole,
    Start,
    Middle,
    End,
}

/// An axis of a shadow: a side of the rectangle with the blur at both ends.
#[derive(Debug, Clone, Copy)]
struct Axis {
    length: f64,
    /// How far the ends reach into the side: over the corners, to where the blur does not notice them.
    end: f64,
    /// How far the shadow reaches out of the side.
    reach: f64,
    /// Whether the side is cut.
    cut: bool,
}

impl Axis {
    fn new(length: f32, largest_radius: f32, reach: f32) -> Self {
        let reach = f64::from(reach);
        let end = f64::from(largest_radius) + reach;
        let length = f64::from(length);
        Axis { length, end, reach, cut: length > 2.0 * end }
    }

    fn parts(&self) -> &'static [Part] {
        if self.cut { &[Part::Start, Part::Middle, Part::End] } else { &[Part::Whole] }
    }

    /// Where a part is painted, from and to. The stretched one goes on below the halves of the ends.
    fn extent(&self, part: Part) -> (f64, f64) {
        match part {
            Part::Whole => (-self.reach, self.length + self.reach),
            Part::Start => (-self.reach, self.end),
            Part::Middle => (self.end / 2.0, self.length - self.end / 2.0),
            Part::End => (self.length - self.end, self.length + self.reach),
        }
    }

    /// The same axis with the shortest side that is cut in the same way: what the images are made
    /// of, so that they do not depend on the box that is painted first.
    fn shortest(self) -> Self {
        Axis { length: if self.cut { 2.0 * self.end } else { self.length }, ..self }
    }

    /// The centers of the samples of a part.
    fn samples(&self, part: Part, pitch: f64) -> Vec<f64> {
        if part == Part::Middle {
            return vec![self.length / 2.0];
        }
        let (from, to) = self.extent(part);
        let count = (((to - from) / pitch).ceil() as usize).clamp(1, MAX_SAMPLES);
        (0..count).map(|i| from + (to - from) * (i as f64 + 0.5) / count as f64).collect()
    }
}

/// The radii, the deviation and the opacity, as bits.
type ShapeKey = [u32; 10];
/// A part of an axis, and the length of the shortest side that is cut like it, as bits.
type PartKey = (Part, u32);
type Tile = IndirectReference<ImageXObject>;

/// The masks that are in the file, and the images that they are made of.
#[derive(Default)]
pub(super) struct ShadowMasks {
    masks: HashMap<([u32; 2], ShapeKey), FormReference>,
    tiles: HashMap<(ShapeKey, PartKey, PartKey), Tile>,
}

impl ShadowMasks {
    fn shape_key(blurred: &BlurredRect) -> ShapeKey {
        let mut key = [0; 10];
        for (bits, (rx, ry)) in key.chunks_exact_mut(2).zip(blurred.radii) {
            bits.copy_from_slice(&[rx.to_px().to_bits(), ry.to_px().to_bits()]);
        }
        key[8..].copy_from_slice(&[blurred.deviation.to_bits(), blurred.opacity.to_bits()]);
        key
    }

    fn mask_key(blurred: &BlurredRect) -> ([u32; 2], ShapeKey) {
        let BlurredRect { rect, .. } = blurred;
        ([rect.width.to_px().to_bits(), rect.height.to_px().to_bits()], Self::shape_key(blurred))
    }

    /// Writes the mask of `blurred`, unless there is one for a rectangle of the same size and shape.
    pub(super) fn embed(&mut self, context: &mut DocumentContext<'_>, blurred: &BlurredRect) -> Result<(), Error> {
        let key = Self::mask_key(blurred);
        if self.masks.contains_key(&key) {
            return Ok(());
        }
        super::require_transparency(context, "a blurred `box-shadow`")?;
        let largest = |radius: fn(&(PixelLength, PixelLength)) -> f32| blurred.radii.iter().map(radius).fold(0.0, f32::max);
        let columns = Axis::new(blurred.rect.width.to_px(), largest(|r| r.0.to_px()), blurred.reach());
        let rows = Axis::new(blurred.rect.height.to_px(), largest(|r| r.1.to_px()), blurred.reach());

        let mut parts: Vec<(Part, Part)> =
            rows.parts().iter().flat_map(|&row| columns.parts().iter().map(move |&column| (column, row))).collect();
        // the ends are over what is stretched: first the middle, then the sides, then the corners
        parts.sort_by_key(|&(column, row)| u8::from(column != Part::Middle) + u8::from(row != Part::Middle));
        let mut images = Vec::with_capacity(parts.len());
        for (column, row) in parts {
            let tile = self.tile(context, blurred, (columns, column), (rows, row))?;
            images.push((tile, columns.extent(column), rows.extent(row)));
        }

        // the origin of the mask is its lower left corner (see `soft_mask`)
        let pt = |px: f64| px * Pt::from(PixelLength(1.0)).0;
        let (left, bottom) = (-columns.reach, rows.length + rows.reach);
        let bbox = [Pt(0.0), Pt(0.0), Pt(pt(columns.length + 2.0 * columns.reach)), Pt(pt(rows.length + 2.0 * rows.reach))];
        let mask = context.write_form(bbox, Some(TransparencyGroup::new(ColorSpace::DeviceGray)), |form| {
            for (tile, (x0, x1), (y0, y1)) in images {
                let key = form.resources.add_xobject(tile);
                form.content.save_graphics_state()?;
                form.content.concatenate_matrix(Matrix::new(pt(x1 - x0), 0.0, 0.0, pt(y1 - y0), pt(x0 - left), pt(bottom - y1)))?;
                form.content.paint_xobject(&key)?;
                form.content.restore_graphics_state()?;
            }
            Ok(())
        })?;
        self.masks.insert(key, mask);
        Ok(())
    }

    fn tile(
        &mut self,
        context: &mut DocumentContext<'_>,
        blurred: &BlurredRect,
        (columns, column): (Axis, Part),
        (rows, row): (Axis, Part),
    ) -> Result<Tile, Error> {
        let (columns, rows) = (columns.shortest(), rows.shortest());
        let key = |axis: Axis, part| (part, (axis.length as f32).to_bits());
        let key = (Self::shape_key(blurred), key(columns, column), key(rows, row));
        if let Some(&tile) = self.tiles.get(&key) {
            return Ok(tile);
        }
        // PDF/A does not allow to ask for interpolation: half the steps between the samples then
        let interpolate = context.pdfa().is_none();
        let longest = |axis: Axis| axis.parts().iter().map(|&part| axis.extent(part)).map(|(from, to)| to - from).fold(0.0, f64::max);
        let pitch = (f64::from(blurred.deviation) / if interpolate { 4.0 } else { 8.0 })
            .max(MIN_PITCH)
            .max(longest(columns).max(longest(rows)) / MAX_SAMPLES as f64);
        let length = |axis: Axis| PixelLength(axis.length as f32);
        let shape = BlurredRect {
            rect: Rect { width: length(columns), height: length(rows), ..Rect::default() },
            ..blurred.clone()
        }
        .at_pitch(pitch);
        let (xs, ys) = (columns.samples(column, pitch), rows.samples(row, pitch));
        let samples = shape.coverage(&xs, &ys).into_iter().map(|value| (value * blurred.opacity * 255.0).round() as u8).collect();
        let mut image = Image::from_gray8(xs.len() as u32, ys.len() as u32, samples).map_err(Error::other)?;
        image.interpolate = interpolate;
        let tile = context.write_image(image)?;
        self.tiles.insert(key, tile);
        Ok(tile)
    }

    /// Fills `blurred` with the current fill colour. Its mask has to be in the file ([`Self::embed`]).
    pub(super) fn paint(
        &self,
        page: &mut PageContext<'_, '_>,
        blurred: &BlurredRect,
        page_height: PixelLength,
    ) -> Result<(), Error> {
        let Some(&mask) = self.masks.get(&Self::mask_key(blurred)) else {
            return Ok(()); // it could not be written, which was reported
        };
        let (rect, reach) = (blurred.rect, PixelLength(blurred.reach()));
        page.content.save_graphics_state()?;
        page.content.concatenate_matrix(Matrix::new(
            1.0, 0.0, 0.0, 1.0, Pt::from(rect.x - reach).0, Pt::from(page_height - rect.y - rect.height - reach).0,
        ))?;
        page.apply_ext_gstate(ExtGState::new().with_soft_mask(SoftMask::luminosity(mask)))?;
        page.content.rect(
            Pt(0.0),
            Pt(0.0),
            Pt::from(rect.width + reach * 2.0),
            Pt::from(rect.height + reach * 2.0),
        )?;
        page.content.fill_path()?;
        page.content.restore_graphics_state()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_side_with_room_for_both_ends_is_cut() {
        let short = Axis::new(59.0, 12.0, 18.0);
        assert!(!short.cut);
        assert_eq!(short.extent(Part::Whole), (-18.0, 77.0));
        let long = Axis::new(100.0, 12.0, 18.0);
        assert!(long.cut);
        assert_eq!((long.extent(Part::Start), long.extent(Part::End)), ((-18.0, 30.0), (70.0, 118.0)));
        // the ends cover the stretched part where it ends
        assert_eq!(long.extent(Part::Middle), (15.0, 85.0));
        assert_eq!(long.samples(Part::Middle, 1.0).len(), 1);
        assert_eq!(long.shortest().samples(Part::Start, 1.0).len(), 48);
    }
}
