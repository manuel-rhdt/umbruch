//! Soft masks that also the viewer of Safari on iOS puts in the right place.
//!
//! It differs from the standard in two ways (seen in December 2026; the Preview app of iOS has neither):
//!
//! - What the form of a mask has at negative coordinates is lost. So a mask is moved to where it has
//!   none ([`MaskForm`]).
//! - In a mask that is set inside of a form XObject, the matrix that the form is painted with counts
//!   twice. So a drawing with soft masks is not made a form ([`has_soft_mask`]).

use std::io::Error;

use lemon_pdf::content::Matrix;
use lemon_pdf::form::{FormReference, TransparencyGroup};
use lemon_pdf::graphics_state::{ExtGState, SoftMask};
use lemon_pdf::{DocumentContext, Pt};

use super::{gradient, PageContext};
use crate::display_list::DisplayItem;

/// The form of a soft mask, moved so that nothing of it has negative coordinates.
#[derive(Debug, Clone, Copy)]
pub(super) struct MaskForm {
    form: FormReference,
    /// Where the origin of the form is, in the coordinates that the mask is made for: whole numbers,
    /// so that moving there and back is exact.
    origin: (f64, f64),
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
        let origin = (left.floor().min(0.0), bottom.floor().min(0.0));
        let bbox = [Pt(left - origin.0), Pt(bottom - origin.1), Pt(right - origin.0), Pt(top - origin.1)];
        let form = context.write_form(bbox, Some(group), |form| {
            translate(form, (-origin.0, -origin.1))?;
            paint(form)
        })?;
        Ok(MaskForm { form, origin })
    }

    /// Sets `state` with this mask, whose kind `mask` says, in the current coordinates.
    pub(super) fn apply(
        &self,
        page: &mut PageContext<'_, '_>,
        state: ExtGState,
        mask: fn(FormReference) -> SoftMask,
    ) -> Result<(), Error> {
        // a mask has the coordinates that are current when it is set
        translate(page, self.origin)?;
        page.apply_ext_gstate(state.with_soft_mask(mask(self.form)))?;
        translate(page, (-self.origin.0, -self.origin.1))
    }
}

fn translate(context: &mut PageContext<'_, '_>, (x, y): (f64, f64)) -> Result<(), Error> {
    if (x, y) == (0.0, 0.0) {
        return Ok(());
    }
    context.content.concatenate_matrix(Matrix::new(1.0, 0.0, 0.0, 1.0, x, y))
}

/// Whether painting `items` sets a soft mask.
pub(super) fn has_soft_mask<'a>(mut items: impl Iterator<Item = &'a DisplayItem>) -> bool {
    items.any(|item| match item {
        DisplayItem::BeginGroup { mask, .. } => mask.is_some(),
        DisplayItem::BlurredRect(_) => true,
        DisplayItem::Gradient(resolved) => gradient::has_varying_alpha(resolved),
        DisplayItem::BlendGroup(group) => group.layers.iter().any(|layer| gradient::has_varying_alpha(&layer.gradient)),
        DisplayItem::DrawSubscene { scene, .. } => has_soft_mask(scene.drawing.items()),
        _ => false,
    })
}
