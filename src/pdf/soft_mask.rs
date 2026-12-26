//! Soft masks that also the viewer of Safari on iOS puts in the right place.
//!
//! It differs from the standard in three ways (seen in December 2026; the Preview app of iOS does not):
//!
//! - It only has what a mask has between 0 and the size of the page, in the coordinates of the mask
//!   itself, however large that is on the page. A mask that is outside of that as a whole is ignored.
//!   So a mask starts at the origin and is scaled down to a few units ([`MaskForm`]).
//! - A mask is only in the right place if it is set in the content of a page, or of a form that is a
//!   transparency group and is placed by the current matrix. In a form that is no group this matrix
//!   counts twice, as long as it is not the identity. A mask is misplaced, too, if it is set in the
//!   cell of a pattern that is rotated (but not in a form in that cell), and lost in a group that is
//!   placed by its own `/Matrix`. So a drawing with soft masks is a group ([`group_for`]).
//! - Blend modes in a group do not see what is behind the group, as if it were isolated. So a drawing
//!   that has soft masks and blend modes is no form at all ([`is_painted_in_place`]).

use std::io::Error;

use lemon_pdf::content::Matrix;
use lemon_pdf::form::{FormReference, TransparencyGroup};
use lemon_pdf::graphics_state::{ExtGState, FillRule, SoftMask};
use lemon_pdf::{DocumentContext, Pt};

use super::{gradient, PageContext};
use crate::display_list::{DisplayItem, Subscene};
use crate::style::properties::specified::BlendMode;

/// No mask is wider or higher than this many units. It has to be less than the size of any page.
const SIZE: f64 = 50.0;

/// The form of a soft mask, moved to the origin and scaled down.
#[derive(Debug, Clone, Copy)]
pub(super) struct MaskForm {
    form: FormReference,
    /// Where the origin of the form is, in the coordinates that the mask is made for: whole numbers,
    /// so that moving there and back is exact.
    origin: (f64, f64),
    /// How much larger the mask is than its form: 1, 2, 5, 10, 20, 50 and so on. All of them have an
    /// inverse with few digits, so that scaling there and back is exact.
    scale: f64,
}

/// The scale of a mask that is `extent` wide or high.
fn scale_for(extent: f64) -> f64 {
    let mut scale = 1.0;
    for factor in [2.0, 2.5, 2.0].into_iter().cycle() {
        if extent.is_nan() || extent <= SIZE * scale {
            break;
        }
        scale *= factor;
    }
    scale
}

impl MaskForm {
    /// Writes the form that `paint` paints, which reaches over `bbox`.
    pub(super) fn write(
        context: &mut DocumentContext<'_>,
        bbox: [Pt; 4],
        group: TransparencyGroup,
        paint: impl FnOnce(&mut PageContext<'_, '_>) -> Result<(), Error>,
    ) -> Result<Self, Error> {
        let [left, bottom, right, top] = bbox.map(|Pt(value)| value);
        let origin = (left.floor(), bottom.floor());
        let scale = scale_for((right - origin.0).max(top - origin.1));
        // the numbers of the file have two digits, which is coarse if the scale is large: the box is
        // rounded to the outside then, and the content has the exact one
        let digits = |value: f64, round: fn(f64) -> f64| Pt(round(value / scale * 100.0) / 100.0);
        let bbox = [
            digits(left - origin.0, f64::floor), digits(bottom - origin.1, f64::floor),
            digits(right - origin.0, f64::ceil), digits(top - origin.1, f64::ceil),
        ];
        let form = context.write_form(bbox, Some(group), |form| {
            if scale != 1.0 {
                form.content.concatenate_matrix(Matrix::new(1.0 / scale, 0.0, 0.0, 1.0 / scale, 0.0, 0.0))?;
            }
            translate(form, (-origin.0, -origin.1))?;
            if scale != 1.0 {
                form.content.rect(Pt(left), Pt(bottom), Pt(right - left), Pt(top - bottom))?;
                form.content.clip(FillRule::NonZero)?;
                form.content.end_path()?;
            }
            paint(form)
        })?;
        Ok(MaskForm { form, origin, scale })
    }

    /// Sets `state` with this mask, whose kind `mask` says, in the current coordinates.
    pub(super) fn apply(
        &self,
        page: &mut PageContext<'_, '_>,
        state: ExtGState,
        mask: fn(FormReference) -> SoftMask,
    ) -> Result<(), Error> {
        // a mask has the coordinates that are current when it is set
        let MaskForm { form, origin: (x, y), scale } = *self;
        if ((x, y), scale) != ((0.0, 0.0), 1.0) {
            page.content.concatenate_matrix(Matrix::new(scale, 0.0, 0.0, scale, x, y))?;
        }
        page.apply_ext_gstate(state.with_soft_mask(mask(form)))?;
        if scale != 1.0 {
            page.content.concatenate_matrix(Matrix::new(1.0 / scale, 0.0, 0.0, 1.0 / scale, 0.0, 0.0))?;
        }
        translate(page, (-x, -y))
    }
}

fn translate(context: &mut PageContext<'_, '_>, (x, y): (f64, f64)) -> Result<(), Error> {
    if (x, y) == (0.0, 0.0) {
        return Ok(());
    }
    context.content.concatenate_matrix(Matrix::new(1.0, 0.0, 0.0, 1.0, x, y))
}

/// The group that the form of a drawing with `items` has to be: one if they set a soft mask. It is not
/// isolated, so that everything looks as it does without the group.
pub(super) fn group_for<'a>(items: impl Iterator<Item = &'a DisplayItem>) -> Option<TransparencyGroup> {
    has_soft_mask(items).then_some(TransparencyGroup { color_space: None, isolated: false, knockout: false })
}

/// Whether the drawing `scene` is painted wherever it is used, and not in a form.
pub(super) fn is_painted_in_place(scene: &Subscene) -> bool {
    has_soft_mask(scene.drawing.items()) && has_blend_mode(scene.drawing.items())
}

fn has_blend_mode<'a>(mut items: impl Iterator<Item = &'a DisplayItem>) -> bool {
    items.any(|item| match item {
        DisplayItem::BeginGroup { blend, .. } => *blend != BlendMode::Normal,
        DisplayItem::DrawSubscene { scene, .. } => has_blend_mode(scene.drawing.items()),
        _ => false,
    })
}

/// Whether painting `items` sets a soft mask.
fn has_soft_mask<'a>(mut items: impl Iterator<Item = &'a DisplayItem>) -> bool {
    items.any(|item| match item {
        DisplayItem::BeginGroup { mask, .. } => mask.is_some(),
        DisplayItem::BlurredRect(_) => true,
        DisplayItem::Gradient(resolved) => gradient::has_varying_alpha(resolved),
        DisplayItem::BlendGroup(group) => group.layers.iter().any(|layer| gradient::has_varying_alpha(&layer.gradient)),
        DisplayItem::DrawSubscene { scene, .. } => has_soft_mask(scene.drawing.items()),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_makes_masks_small_and_has_a_short_inverse() {
        assert_eq!([0.0, 50.0, 50.1, 100.0, 101.0, 251.0, 842.0, 16384.0].map(scale_for), [1.0, 1.0, 2.0, 2.0, 5.0, 10.0, 20.0, 500.0]);
        for extent in [60.0, 300.0, 1000.0, 5000.0, 1e6] {
            let scale = scale_for(extent);
            assert!(extent / scale <= SIZE);
            // six digits are what the file has
            assert_eq!((1e6 / scale).round() / 1e6 * scale, 1.0, "{scale}");
        }
        assert_eq!(scale_for(f64::NAN), 1.0);
    }
}
