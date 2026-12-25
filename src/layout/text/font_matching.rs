//! What the font properties ask of a font, and how it is found: which face of a family matches
//! best (CSS Fonts 4, § 5.2), and which instance of it is used if its font is variable (§ 7.2).

use crate::style::font_face::{FaceDescriptors, FaceStyle};
use crate::style::properties::computed::{self, FontStyle, FontWeight, PixelLength};
use crate::style::properties::font_features::Tag as AxisTag;
use crate::style::properties::specified::{FontStretch, FontVariationSettings};

const WEIGHT: AxisTag = *b"wght";
const WIDTH: AxisTag = *b"wdth";
const SLANT: AxisTag = *b"slnt";
const ITALIC: AxisTag = *b"ital";
pub(super) const OPTICAL_SIZE: AxisTag = *b"opsz";

/// What the font properties ask of the fonts of a text, next to `font-family`: everything that
/// chooses the face of a family and the instance of a variable font.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct FontRequest {
    pub weight: FontWeight,
    pub stretch: FontStretch,
    pub style: FontStyle,
    pub variation_settings: FontVariationSettings,
    /// The font size, if a font of the text has different glyphs for different sizes and
    /// `font-optical-sizing` allows them. It is left out for all other text, so that fonts and
    /// caches are shared by the text of all sizes (see `FontContext::request`).
    pub optical_size: Option<PixelLength>,
    /// Whether variable fonts are used as their default instance, whatever the rest asks for. The
    /// text of SVG images and formulas is laid out by libraries that read the font file on their
    /// own and do not know the instances.
    pub default_instance: bool,
}

impl FontRequest {
    /// What `font` asks for, without an optical size.
    pub fn new(font: &computed::Font) -> Self {
        FontRequest {
            weight: font.font_weight,
            stretch: font.font_stretch,
            style: font.font_style.clone(),
            variation_settings: font.font_variation_settings.clone(),
            optical_size: None,
            default_instance: false,
        }
    }

    /// A weight and a style, and the initial values of the other properties.
    pub fn of(weight: FontWeight, style: FontStyle) -> Self {
        FontRequest { weight, style, ..FontRequest::default() }
    }

    /// The same request with the default instances of variable fonts.
    pub fn for_default_instance(self) -> Self {
        FontRequest { default_instance: true, ..self }
    }

    /// The values for the axes of a font with the axes `has_axis` that is used for this request
    /// as the face `face`, in the order in which they are applied: a later value of an axis
    /// replaces an earlier one (CSS Fonts 4, § 7.2). The caller limits them to the values that the
    /// font supports.
    pub(super) fn axis_settings(
        &self,
        face: &FaceDescriptors,
        has_axis: impl Fn(AxisTag) -> bool,
    ) -> Vec<(AxisTag, f32)> {
        if self.default_instance {
            return Vec::new();
        }
        let clamp = |value: f32, range: Option<(f32, f32)>| {
            range.map_or(value, |(lo, hi)| value.max(lo).min(hi))
        };
        let mut settings = vec![
            (WEIGHT, clamp(self.weight.0, face.weight)),
            (WIDTH, clamp(self.stretch.percent(), face.stretch)),
        ];
        // The style turns one of the two axes on, never both, and the other one off. The values are
        // the ones that the matching has found in the face, whose descriptor says whether that is
        // italic or slanted. The `slnt` axis counts angles counter-clockwise, unlike `font-style`.
        let slanted = |angle: f32| (0.0, -angle);
        let italic = if has_axis(ITALIC) { (1.0, 0.0) } else { slanted(FontStyle::DEFAULT_ANGLE) };
        let (ital, slnt) = match (face.style, &self.style) {
            (Some(FaceStyle::Normal), _) => slanted(0.0),
            (Some(FaceStyle::Italic), _) | (None, FontStyle::Italic) => italic,
            (Some(FaceStyle::Oblique(lo, hi)), style) => slanted(clamp(angle_of(style), Some((lo, hi)))),
            (None, style) => slanted(angle_of(style)),
        };
        settings.extend([(ITALIC, ital), (SLANT, slnt)]);
        // The optical size of the descriptor stays: `font-optical-sizing: auto` leaves it open whether
        // the size of the text is used, and the web-platform-tests want it like this
        // (font-variation-settings-descriptor-03.html), although § 7.2 lists the property after
        // the descriptor. A unit of the axis is a CSS pixel.
        settings.extend(self.optical_size.map(|size| (OPTICAL_SIZE, size.to_px())));
        settings.extend(face.variation_settings.iter());
        settings.extend(self.variation_settings.iter());
        settings
    }
}

/// A short text that is the same for equal requests only.
impl std::fmt::Display for FontRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}|{:?}", self.weight.0, self.style)?;
        if self.stretch != FontStretch::default() {
            write!(f, "|{}%", self.stretch.percent())?;
        }
        for (tag, value) in self.variation_settings.iter() {
            write!(f, "|{}={value}", tag.escape_ascii())?;
        }
        if let Some(size) = self.optical_size {
            write!(f, "|{}px", size.to_px())?;
        }
        if self.default_instance {
            f.write_str("|default instance")?;
        }
        Ok(())
    }
}

/// The angle in degrees that a slanted font has for `style`.
fn angle_of(style: &FontStyle) -> f32 {
    match style {
        FontStyle::Normal => 0.0,
        FontStyle::Italic => FontStyle::DEFAULT_ANGLE,
        FontStyle::Oblique(angle) => angle.get(),
    }
}

/// The step of the matching algorithm at which a face is found for the value of a property, and
/// the distance of the face from that value, by which faces of the same step are ordered. The
/// smallest rank is the best.
type Rank = (u8, f32);

/// Of the faces of a family, given by what they are for, the one that matches the request best
/// (CSS Fonts 4, § 5.2): first the width, then the style, then the weight. Of equal faces the
/// later one is taken.
pub(super) fn best_face<'a>(
    faces: impl IntoIterator<Item = &'a FaceDescriptors>,
    request: &FontRequest,
) -> Option<usize> {
    let rank = |face: &FaceDescriptors| {
        [
            stretch_rank(face.stretch.unwrap_or((100.0, 100.0)), request.stretch.percent()),
            style_rank(face.style.unwrap_or(FaceStyle::Normal), &request.style),
            weight_rank(face.weight.unwrap_or((400.0, 400.0)), request.weight.0),
        ]
    };
    // Every step of the algorithm keeps the faces that have the value it has found, which are the
    // ones of the smallest rank: the order of the ranks is the lexicographic one.
    let compare = |a: &[Rank; 3], b: &[Rank; 3]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    faces
        .into_iter()
        .map(rank)
        .enumerate()
        .min_by(|(i, a), (j, b)| compare(a, b).then(j.cmp(i)))
        .map(|(index, _)| index)
}

/// A face that is for the width, or else the nearest one in the direction that the width asks
/// for: narrower faces first for widths up to the normal one, and wider ones first above that.
fn stretch_rank((lo, hi): (f32, f32), wanted: f32) -> Rank {
    let narrower_first = wanted <= FontStretch::NORMAL_PERCENT;
    if hi < wanted {
        (if narrower_first { 1 } else { 2 }, wanted - hi)
    } else if lo > wanted {
        (if narrower_first { 2 } else { 1 }, lo - wanted)
    } else {
        (0, 0.0)
    }
}

/// From this angle on an oblique font does for an italic one, and larger angles are preferred to
/// smaller ones.
const OBLIQUE_THRESHOLD: f32 = 11.0;

/// The rank of a face for the style, where `normal` is `oblique 0deg`.
fn style_rank(face: FaceStyle, wanted: &FontStyle) -> Rank {
    if *wanted == FontStyle::Italic {
        return match face {
            FaceStyle::Italic => (0, 0.0),
            FaceStyle::Oblique(lo, hi) if hi >= OBLIQUE_THRESHOLD => (1, (lo - OBLIQUE_THRESHOLD).max(0.0)),
            FaceStyle::Oblique(_, hi) if hi > 0.0 => (2, OBLIQUE_THRESHOLD - hi),
            FaceStyle::Normal => (3, 0.0),
            FaceStyle::Oblique(_, hi) => (4, -hi),
        };
    }
    let wanted = angle_of(wanted);
    let (lo, hi) = match face {
        FaceStyle::Normal => (0.0, 0.0),
        FaceStyle::Italic => return (3, 0.0),
        // (for an angle to the left everything is mirrored)
        FaceStyle::Oblique(lo, hi) => if wanted < 0.0 { (-hi, -lo) } else { (lo, hi) },
    };
    let wanted = wanted.abs();
    let larger_first = wanted >= OBLIQUE_THRESHOLD;
    if lo <= wanted && wanted <= hi {
        (0, 0.0)
    } else if lo > wanted {
        (if larger_first { 1 } else { 2 }, lo - wanted)
    } else if hi > 0.0 {
        (if larger_first { 2 } else { 1 }, wanted - hi)
    } else {
        (4, -hi)
    }
}

/// A face that is for the weight, or else the nearest one in the direction that the weight asks
/// for: heavier first for weights above 500 and lighter first for those below 400, and for the
/// weights in between up to 500, then lighter ones, then heavier ones.
fn weight_rank((lo, hi): (f32, f32), wanted: f32) -> Rank {
    if hi < wanted {
        (if wanted < 400.0 { 1 } else { 2 }, wanted - hi)
    } else if lo > wanted {
        let step = if wanted < 400.0 {
            2
        } else if wanted > 500.0 || lo <= 500.0 {
            1
        } else {
            3
        };
        (step, lo - wanted)
    } else {
        (0, 0.0)
    }
}

/// The width class of the installed fonts that is the closest to `stretch`.
pub(super) fn stretch_class(stretch: FontStretch) -> fontdb::Stretch {
    use fontdb::Stretch::*;
    let classes = [
        (UltraCondensed, 50.0),
        (ExtraCondensed, 62.5),
        (Condensed, 75.0),
        (SemiCondensed, 87.5),
        (Normal, 100.0),
        (SemiExpanded, 112.5),
        (Expanded, 125.0),
        (ExtraExpanded, 150.0),
        (UltraExpanded, 200.0),
    ];
    let distance = |percent: f32| (percent - stretch.percent()).abs();
    classes
        .into_iter()
        .min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)))
        .map_or(Normal, |(class, _)| class)
}

/// The style class of the installed fonts for `style`.
pub(super) fn style_class(style: &FontStyle) -> fontdb::Style {
    match style {
        FontStyle::Normal => fontdb::Style::Normal,
        FontStyle::Italic => fontdb::Style::Italic,
        FontStyle::Oblique(_) => fontdb::Style::Oblique,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::properties::specified::AxisValue;
    use FaceStyle::{Italic, Normal, Oblique};

    fn weights(lo: f32, hi: f32) -> FaceDescriptors {
        FaceDescriptors { weight: Some((lo, hi)), ..Default::default() }
    }

    fn styled(weight: f32, style: FaceStyle) -> FaceDescriptors {
        FaceDescriptors { style: Some(style), ..weights(weight, weight) }
    }

    fn slanted(angle: f32) -> FontStyle {
        FontStyle::Oblique(AxisValue::new(angle))
    }

    fn stretch(percent: f32) -> FontStretch {
        use crate::style::properties::specified::PropertyValue;
        FontStretch::from_css_property_value(&mut cssparser::Parser::new(&format!("{percent}%"))).unwrap()
    }

    /// The index of the face that is chosen for `weight` and `style`.
    fn chosen(faces: &[FaceDescriptors], weight: f32, style: FontStyle) -> Option<usize> {
        best_face(faces, &FontRequest::of(FontWeight(weight), style))
    }

    #[test]
    fn faces_are_matched_by_weight() {
        let chosen = |faces: &[FaceDescriptors], weight| chosen(faces, weight, FontStyle::Normal);
        let f = [weights(300.0, 300.0), weights(400.0, 400.0), weights(600.0, 600.0), weights(800.0, 800.0)];
        // a face for the weight
        assert_eq!(chosen(&f, 400.0), Some(1));
        assert_eq!(chosen(&f, 800.0), Some(3));
        // above 500: heavier first, then lighter
        assert_eq!(chosen(&f, 700.0), Some(3));
        assert_eq!(chosen(&f, 900.0), Some(3));
        // below 400: lighter first, then heavier
        assert_eq!(chosen(&f, 200.0), Some(0));
        assert_eq!(chosen(&f, 350.0), Some(0));
        // 500: 400 if there is no 500, before the heavier faces
        assert_eq!(chosen(&f, 500.0), Some(1));
        // 400 to 500: a face between the weight and 500 comes first
        let g = [weights(300.0, 300.0), weights(450.0, 450.0), weights(700.0, 700.0)];
        assert_eq!(chosen(&g, 400.0), Some(1));
        assert_eq!(chosen(&g, 500.0), Some(1));
        // ranges contain their weights
        let r = [weights(100.0, 300.0), weights(500.0, 900.0)];
        assert_eq!(chosen(&r, 250.0), Some(0));
        assert_eq!(chosen(&r, 700.0), Some(1));
        // 400 looks at the weights up to 500 first, and the second face starts at 500
        assert_eq!(chosen(&r, 400.0), Some(1));
        assert_eq!(chosen(&r, 450.0), Some(1));
        assert_eq!(chosen(&r, 350.0), Some(0));
        // the later of equal faces wins
        let twice = [weights(400.0, 400.0), weights(400.0, 400.0)];
        assert_eq!(chosen(&twice, 400.0), Some(1));
        assert_eq!(chosen(&[], 400.0), None);
        // `auto` is matched like `normal`
        let auto = [FaceDescriptors::default(), weights(700.0, 700.0)];
        assert_eq!(chosen(&auto, 400.0), Some(0));
        assert_eq!(chosen(&auto, 600.0), Some(1));
    }

    #[test]
    fn faces_are_matched_by_style_before_the_weight() {
        let oblique = Oblique(14.0, 14.0);
        // italic prefers oblique, normal prefers oblique to italic; the style wins
        let s = [styled(400.0, Normal), styled(700.0, Italic), styled(400.0, oblique)];
        assert_eq!(chosen(&s, 700.0, FontStyle::Normal), Some(0));
        assert_eq!(chosen(&s, 400.0, FontStyle::Italic), Some(1));
        assert_eq!(chosen(&s, 700.0, FontStyle::oblique()), Some(2));
        let o = [styled(400.0, Normal), styled(400.0, oblique)];
        assert_eq!(chosen(&o, 400.0, FontStyle::Italic), Some(1));
        let i = [styled(400.0, Italic), styled(400.0, oblique)];
        assert_eq!(chosen(&i, 400.0, FontStyle::Normal), Some(1));
    }

    #[test]
    fn slanted_faces_are_matched_by_their_angle() {
        let faces = |ranges: &[(f32, f32)]| {
            ranges.iter().map(|&(lo, hi)| styled(400.0, Oblique(lo, hi))).collect::<Vec<_>>()
        };
        let chosen = |faces: &[FaceDescriptors], style| chosen(faces, 400.0, style).unwrap();
        let f = faces(&[(5.0, 8.0), (20.0, 30.0), (40.0, 50.0)]);
        // from 11 degrees on: larger angles first, then smaller ones
        assert_eq!(chosen(&f, slanted(25.0)), 1);
        assert_eq!(chosen(&f, slanted(32.0)), 2);
        assert_eq!(chosen(&f, slanted(60.0)), 2);
        assert_eq!(chosen(&f, slanted(11.0)), 1);
        // below: smaller angles first
        assert_eq!(chosen(&f, slanted(10.0)), 0);
        assert_eq!(chosen(&f, slanted(3.0)), 0);
        // italic asks for 11 degrees or more
        assert_eq!(chosen(&f, FontStyle::Italic), 1);
        assert_eq!(chosen(&faces(&[(2.0, 5.0), (3.0, 9.0), (-20.0, -11.0)]), FontStyle::Italic), 1);
        // normal is no angle at all, and the smallest one if there is none without
        assert_eq!(chosen(&f, FontStyle::Normal), 0);
        assert_eq!(chosen(&faces(&[(5.0, 8.0), (-3.0, 3.0), (-9.0, -1.0)]), FontStyle::Normal), 1);
        // an upright face comes before one that is slanted the other way
        let g = [styled(400.0, Oblique(-14.0, -14.0)), styled(400.0, Normal)];
        assert_eq!(chosen(&g, slanted(14.0)), 1);
        assert_eq!(chosen(&g, slanted(-14.0)), 0);
        assert_eq!(chosen(&g, slanted(-20.0)), 0);
    }

    #[test]
    fn faces_are_matched_by_width_before_everything_else() {
        let face = |lo, hi, style| FaceDescriptors { stretch: Some((lo, hi)), ..styled(400.0, style) };
        let chosen = |faces: &[FaceDescriptors], percent, style| {
            best_face(faces, &FontRequest { stretch: stretch(percent), style, ..Default::default() }).unwrap()
        };
        let f = [face(50.0, 60.0, Normal), face(75.0, 80.0, Italic), face(125.0, 150.0, Normal)];
        assert_eq!(chosen(&f, 78.0, FontStyle::Normal), 1);
        // up to 100%: narrower ones first, above that wider ones
        assert_eq!(chosen(&f, 100.0, FontStyle::Normal), 1);
        assert_eq!(chosen(&f, 70.0, FontStyle::Normal), 0);
        assert_eq!(chosen(&f, 40.0, FontStyle::Normal), 0);
        assert_eq!(chosen(&f, 110.0, FontStyle::Normal), 2);
        assert_eq!(chosen(&f, 200.0, FontStyle::Normal), 2);
        assert_eq!(chosen(&f[..2], 200.0, FontStyle::Normal), 1);
    }

    #[test]
    fn installed_fonts_have_width_classes() {
        for (percent, class) in [
            (100.0, fontdb::Stretch::Normal),
            (75.0, fontdb::Stretch::Condensed),
            (10.0, fontdb::Stretch::UltraCondensed),
            (127.0, fontdb::Stretch::Expanded),
            (400.0, fontdb::Stretch::UltraExpanded),
        ] {
            assert_eq!(stretch_class(stretch(percent)), class, "{percent}");
        }
    }

    /// The value that `tag` has in the end.
    fn axis(tag: &AxisTag, request: &FontRequest, face: &FaceDescriptors, axes: &[&AxisTag]) -> Option<f32> {
        let settings = request.axis_settings(face, |tag| axes.contains(&&tag));
        settings.iter().rev().find(|(other, _)| other == tag).map(|(_, value)| *value)
    }

    #[test]
    fn the_properties_set_the_axes_within_the_descriptors() {
        let request = FontRequest { stretch: stretch(50.0), ..FontRequest::of(FontWeight(700.0), FontStyle::Normal) };
        // `auto` does not limit them
        assert_eq!(axis(b"wght", &request, &FaceDescriptors::default(), &[]), Some(700.0));
        assert_eq!(axis(b"wdth", &request, &FaceDescriptors::default(), &[]), Some(50.0));
        let face = FaceDescriptors { stretch: Some((75.0, 100.0)), ..weights(100.0, 600.0) };
        assert_eq!(axis(b"wght", &request, &face, &[]), Some(600.0));
        assert_eq!(axis(b"wdth", &request, &face, &[]), Some(75.0));
        // the default instance has no settings at all
        assert_eq!(axis(b"wght", &request.for_default_instance(), &face, &[]), None);
    }

    #[test]
    fn the_style_sets_the_italic_or_the_slant_axis() {
        let value = |style: FontStyle, face: Option<FaceStyle>, axes: &[&AxisTag]| {
            let request = FontRequest { style, ..Default::default() };
            let face = FaceDescriptors { style: face, ..Default::default() };
            (axis(b"ital", &request, &face, axes).unwrap(), axis(b"slnt", &request, &face, axes).unwrap())
        };
        let both: &[&AxisTag] = &[b"ital", b"slnt"];
        // the descriptor says what the font is, and the other axis is 0
        assert_eq!(value(FontStyle::Italic, Some(Italic), both), (1.0, 0.0));
        assert_eq!(value(FontStyle::Italic, Some(Oblique(0.0, 20.0)), both), (0.0, -14.0));
        assert_eq!(value(slanted(5.0), Some(Oblique(0.0, 20.0)), both), (0.0, -5.0));
        assert_eq!(value(slanted(30.0), Some(Oblique(0.0, 20.0)), both), (0.0, -20.0));
        assert_eq!(value(slanted(-5.0), Some(Oblique(-10.0, 10.0)), both), (0.0, 5.0));
        assert_eq!(value(FontStyle::Italic, Some(Normal), both), (0.0, 0.0));
        assert_eq!(value(FontStyle::Normal, Some(Italic), both), (1.0, 0.0));
        // without a descriptor the font decides
        assert_eq!(value(FontStyle::Normal, None, both), (0.0, 0.0));
        assert_eq!(value(FontStyle::Italic, None, both), (1.0, 0.0));
        assert_eq!(value(FontStyle::Italic, None, &[b"slnt"]), (0.0, -14.0));
        assert_eq!(value(slanted(8.0), None, both), (0.0, -8.0));
    }

    #[test]
    fn later_steps_override_the_axes_of_earlier_ones() {
        use crate::style::properties::specified::PropertyValue;
        let settings = |css: &str| FontVariationSettings::from_css_property_value(&mut cssparser::Parser::new(css)).unwrap();
        let mut request = FontRequest::of(FontWeight(700.0), FontStyle::Normal);
        let mut face = FaceDescriptors::default();
        request.optical_size = Some(PixelLength(20.0));
        assert_eq!(axis(b"opsz", &request, &face, &[]), Some(20.0));
        face.variation_settings = settings("'wght' 200, 'opsz' 8");
        assert_eq!(axis(b"wght", &request, &face, &[]), Some(200.0));
        assert_eq!(axis(b"opsz", &request, &face, &[]), Some(8.0));
        request.variation_settings = settings("'wght' 900, 'opsz' 30");
        assert_eq!(axis(b"wght", &request, &face, &[]), Some(900.0));
        assert_eq!(axis(b"opsz", &request, &face, &[]), Some(30.0));
    }

    #[test]
    fn different_requests_have_different_names() {
        let base = FontRequest::default();
        let mut names = std::collections::HashSet::new();
        for request in [
            base.clone(),
            FontRequest { weight: FontWeight(401.0), ..base.clone() },
            FontRequest { stretch: stretch(75.0), ..base.clone() },
            FontRequest { style: FontStyle::Italic, ..base.clone() },
            FontRequest { style: slanted(14.0), ..base.clone() },
            FontRequest { style: slanted(13.0), ..base.clone() },
            FontRequest { optical_size: Some(PixelLength(75.0)), ..base.clone() },
            base.for_default_instance(),
        ] {
            assert!(names.insert(request.to_string()), "{request}");
        }
    }
}
