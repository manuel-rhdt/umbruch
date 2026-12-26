//! Which inks the colours of a drawing are painted with.
//!
//! In a document for a CMYK output (`@color-profile device-cmyk`) the neutral sRGB colours of text and vector
//! graphics are painted with the black ink alone ([`BlackInk`]). Whoever prints the file would otherwise make
//! them of all four inks, like every sRGB colour, and small text shows when the plates are not in register.
//!
//! For the same reason the text and the lines that are all of the black ink overprint ([`Inks::overprints`]):
//! they leave the other inks below them, where a hole of the same shape would show the paper at its edge.

use std::borrow::Cow;

use crate::style::properties::computed::{CmykColor, PaintColor};
use crate::style::properties::gradient::Resolved;

/// How the colours of a drawing are painted.
#[derive(Clone, Copy)]
pub(crate) enum Inks<'a> {
    /// Every colour as it is.
    AsWritten,
    /// The neutral sRGB colours with the black ink.
    Black(&'a BlackInk),
    /// Only the brightness of the colours counts, in a luminance mask. That is defined for RGB, and a black ink
    /// is not without light: `device-cmyk()` is converted to sRGB, and nothing is made of ink. In a document for a
    /// CMYK output (`cmyk`) the neutral colours are painted as `DeviceGray`: a reader can take the way from
    /// sRGB to the gray of the mask through the output, where black is not without light either (poppler does).
    Luminance { cmyk: bool },
}

impl Inks<'_> {
    /// The way to paint the content of a luminance mask in a drawing that is painted like this.
    pub fn in_luminance_mask(self) -> Self {
        Inks::Luminance { cmyk: matches!(self, Inks::Black(_) | Inks::Luminance { cmyk: true }) }
    }

    /// The gray that a colour is painted as, with `DeviceGray`, if it is.
    pub fn gray(self, color: PaintColor) -> Option<f64> {
        match (self, color) {
            (Inks::Luminance { cmyk: true }, PaintColor::Srgb(gray)) if gray.red == gray.green && gray.green == gray.blue => {
                Some(f64::from(gray.red) / 255.0)
            }
            _ => None,
        }
    }

    pub fn color(self, color: PaintColor) -> PaintColor {
        match (self, color) {
            (Inks::Black(ink), PaintColor::Srgb(gray)) if gray.red == gray.green && gray.green == gray.blue => {
                let black = ink.amount(f32::from(gray.red) / 255.0);
                PaintColor::Cmyk(CmykColor::new([0.0, 0.0, 0.0, black], gray.alpha))
            }
            (Inks::Luminance { .. }, PaintColor::Cmyk(_)) => PaintColor::Srgb(color.clip_to_srgb()),
            _ => color,
        }
    }

    /// Whether text and lines of this colour (as [`Inks::color`] has it) overprint: the full black ink and no
    /// other. A tint would let the inks below it through and be another colour, and with any other ink the author has
    /// a black of their own, which knocks out.
    pub fn overprints(self, color: PaintColor) -> bool {
        match (self, color) {
            (Inks::Black(_), PaintColor::Cmyk(ink)) => ink.components() == [0.0, 0.0, 0.0, 1.0] && ink.alpha == u8::MAX,
            _ => false,
        }
    }

    pub fn gradient(self, gradient: &Resolved) -> Cow<'_, Resolved> {
        match self {
            Inks::Black(ink) => gradient.with_black_ink(|gray| ink.amount(gray)).map_or(Cow::Borrowed(gradient), Cow::Owned),
            Inks::Luminance { .. } if gradient.has_inks() => Cow::Owned(gradient.without_inks()),
            _ => Cow::Borrowed(gradient),
        }
    }

    /// Tells drawings apart that are written once for every way to paint them.
    pub fn key(self) -> u8 {
        match self {
            Inks::AsWritten => 0,
            Inks::Black(_) => 1,
            Inks::Luminance { cmyk: false } => 2,
            Inks::Luminance { cmyk: true } => 3,
        }
    }
}

/// The amount of the black ink that looks like a gray, on the paper of an ICC profile.
///
/// The naive amount `1 - gray` is much too light: ink on paper gains (with FOGRA39, 50 % of black has a lightness
/// of 65, and the sRGB gray 128 one of 54). So the amount is the one whose luminance is that of the gray, scaled to
/// the range from the full black ink to the paper, as the relative colorimetric intent with black point
/// compensation has it. White is no ink, and black is all of it.
pub(crate) struct BlackInk {
    /// For the grays 0 to 255 of sRGB.
    amounts: [f32; 256],
}

impl BlackInk {
    /// The amounts for the CMYK `profile`, or the naive ones if it cannot be read.
    pub fn new(profile: &[u8]) -> Self {
        let amounts = match luminances(profile) {
            Ok(luminances) => amounts(luminances),
            Err(error) => {
                log::warn!("The black ink of the CMYK profile cannot be measured ({error}): the grays may be too light");
                None
            }
        };
        BlackInk { amounts: amounts.unwrap_or_else(|| std::array::from_fn(|gray| 1.0 - gray as f32 / 255.0)) }
    }

    /// The amount, from 0 to 1, for a gray of sRGB from 0 (black) to 1.
    pub fn amount(&self, gray: f32) -> f32 {
        let position = gray.clamp(0.0, 1.0) * 255.0;
        let index = (position as usize).min(254);
        let t = position - index as f32;
        self.amounts[index] * (1.0 - t) + self.amounts[index + 1] * t
    }
}

fn to_linear(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

/// The luminance of the black ink alone in 256 steps, from none to all of it.
fn luminances(profile: &[u8]) -> Result<[f32; 256], moxcms::CmsError> {
    use moxcms::{ColorProfile, Layout, RenderingIntent, TransformOptions};
    let mut profile = ColorProfile::new_from_slice(profile)?;
    if profile.lut_a_to_b_colorimetric.is_none() {
        // (a profile with one table has it for every intent, ICC.1, 8.3)
        profile.lut_a_to_b_colorimetric = profile.lut_a_to_b_perceptual.clone();
    }
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        prefer_fixed_point: false,
        ..Default::default()
    };
    // (`Rgba` is what moxcms has for four inks)
    let transform = profile.create_transform_f32(Layout::Rgba, &ColorProfile::new_srgb(), Layout::Rgb, options)?;
    let inks: Vec<f32> = (0..256).flat_map(|step| [0.0, 0.0, 0.0, step as f32 / 255.0]).collect();
    let mut colors = [0.0f32; 3 * 256];
    transform.transform(&inks, &mut colors)?;
    Ok(std::array::from_fn(|step| {
        let [r, g, b] = [0, 1, 2].map(|channel| to_linear(colors[3 * step + channel]));
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }))
}

/// The amount of ink for every gray. `None` if more ink does not get dark.
fn amounts(mut luminances: [f32; 256]) -> Option<[f32; 256]> {
    for step in 1..256 {
        luminances[step] = luminances[step].min(luminances[step - 1]);
    }
    let (paper, black) = (luminances[0], luminances[255]);
    if !(paper.is_finite() && black.is_finite() && black < 0.5 * paper) {
        log::warn!("The black ink of the CMYK profile is not dark: the grays may be too light");
        return None;
    }
    Some(std::array::from_fn(|gray| match gray {
        0 => 1.0,
        255 => 0.0,
        _ => {
            let target = black + (paper - black) * to_linear(gray as f32 / 255.0);
            // the first step that is as dark
            let step = luminances.partition_point(|&luminance| luminance > target).clamp(1, 255);
            let (above, below) = (luminances[step - 1], luminances[step]);
            let t = if above > below { ((above - target) / (above - below)).clamp(0.0, 1.0) } else { 1.0 };
            (step as f32 - 1.0 + t) / 255.0
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ink whose lightness is linear in the amount, down to that of `black`.
    fn ink(black: f32) -> [f32; 256] {
        std::array::from_fn(|step| {
            let lightness = 100.0 - (100.0 - black) * step as f32 / 255.0;
            ((lightness + 16.0) / 116.0).powi(3)
        })
    }

    #[test]
    fn the_amount_of_ink_has_the_tone_of_the_gray() {
        let amounts = amounts(ink(20.0)).unwrap();
        assert_eq!((amounts[0], amounts[255]), (1.0, 0.0));
        assert!(amounts.windows(2).all(|pair| pair[0] > pair[1]), "{amounts:?}");
        // the gray 119 has the lightness 50 (0.184 of the light), and the ink has 0.2055 = 0.030 + 0.970 * 0.184
        // there: a lightness of 52.7, which is 59 % of the way to 20
        assert!((amounts[119] - 0.59).abs() < 0.005, "{}", amounts[119]);
    }

    #[test]
    fn an_ink_that_is_not_dark_or_a_bad_profile_gives_the_naive_amounts() {
        assert!(amounts([0.8; 256]).is_none());
        let ink = BlackInk::new(b"not a profile");
        assert_eq!((ink.amount(0.0), ink.amount(1.0)), (1.0, 0.0));
        assert!((ink.amount(0.3) - 0.7).abs() < 1e-5);
    }

    #[test]
    fn only_neutral_srgb_colours_are_painted_with_black_ink() {
        let ink = BlackInk::new(b"");
        let black = Inks::Black(&ink);
        let gray = PaintColor::srgb(51, 51, 51, 128);
        assert_eq!(black.color(gray), PaintColor::Cmyk(CmykColor::new([0.0, 0.0, 0.0, ink.amount(0.2)], 128)));
        let red = PaintColor::srgb(51, 51, 52, 255);
        assert_eq!(black.color(red), red);
        assert_eq!(Inks::AsWritten.color(gray), gray);
        let full = |alpha| black.color(PaintColor::srgb(0, 0, 0, alpha));
        assert!(black.overprints(full(255)) && black.overprints(PaintColor::Cmyk(CmykColor::new([0.0, 0.0, 0.0, 1.0], 255))));
        assert!(!black.overprints(full(254)) && !black.overprints(black.color(gray)) && !black.overprints(red));
        assert!(!black.overprints(PaintColor::Cmyk(CmykColor::new([0.01, 0.0, 0.0, 1.0], 255))));
        assert!(!Inks::AsWritten.overprints(full(255)) && !black.in_luminance_mask().overprints(full(255)));
        let cyan = PaintColor::Cmyk(CmykColor::new([1.0, 0.0, 0.0, 0.0], 255));
        assert_eq!(black.color(cyan), cyan);
        let mask = black.in_luminance_mask();
        assert_eq!(mask.color(cyan), PaintColor::srgb(0, 255, 255, 255));
        assert_eq!(mask.color(gray), gray);
        assert_eq!((mask.gray(gray), mask.gray(red), black.gray(gray)), (Some(0.2), None, None));
        assert_eq!(Inks::AsWritten.in_luminance_mask().gray(gray), None);
    }
}
