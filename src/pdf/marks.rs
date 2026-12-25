//! The boxes of a page that is cut from a larger sheet, and the marks for cutting it and for aligning its plates
//! (`bleed` and `marks` of `@page`).
//!
//! The page itself is the trim box, with its origin in the corner as ever; the sheet around it is larger by the
//! bleed, or if there are marks by the room for them. The marks are outside of the bleed, where they cannot be
//! seen after the page was cut.

use std::io::Error;

use lemon_pdf::Pt;
use lemon_pdf::color_space::SeparationColorSpace;
use lemon_pdf::content::{ArtifactType, ColorOperand, PageContext};
use lemon_pdf::image::ColorSpace;
use lemon_pdf::shading::{Cmyk, Gray};

use crate::display_list::PrintPage;
use crate::style::properties::specified::Marks;

/// The length of the marks: 5 mm.
const LENGTH: f64 = 5.0 * 72.0 / 25.4;
/// The least distance between the page and the marks. (They are never in the bleed.)
const OFFSET: f64 = 6.0;
const LINE_WIDTH: f64 = 0.25;

/// Where the page is on its sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Sheet {
    pub width: Pt,
    pub height: Pt,
    pub bleed: Pt,
    pub marks: Marks,
}

impl Sheet {
    pub fn of(page: &PrintPage) -> Self {
        Sheet { width: page.width.into(), height: page.height.into(), bleed: page.bleed.into(), marks: page.marks }
    }

    /// The page with a margin of `extent` around it.
    fn enlarged(&self, extent: f64) -> [Pt; 4] {
        [Pt(-extent), Pt(-extent), Pt(self.width.0 + extent), Pt(self.height.0 + extent)]
    }

    fn mark_offset(&self) -> f64 {
        self.bleed.0.max(OFFSET)
    }

    pub fn trim_box(&self) -> [Pt; 4] {
        self.enlarged(0.0)
    }

    pub fn bleed_box(&self) -> [Pt; 4] {
        self.enlarged(self.bleed.0)
    }

    pub fn media_box(&self) -> [Pt; 4] {
        self.enlarged(if self.marks.any() { self.mark_offset() + LENGTH } else { self.bleed.0 })
    }

    /// Paints the marks, in the colour of all inks.
    pub fn paint_marks(&self, context: &mut PageContext<'_, '_>) -> Result<(), Error> {
        if !self.marks.any() {
            return Ok(());
        }
        let color = context.resources.add_color_space(match context.pdf_context.output_color_space() {
            Some(ColorSpace::DeviceCMYK) => SeparationColorSpace::registration(Cmyk(1.0, 1.0, 1.0, 1.0)),
            _ => SeparationColorSpace::registration(Gray(0.0)),
        });
        let content = &mut context.content;
        content.begin_artifact(Some(ArtifactType::Page))?;
        content.save_graphics_state()?;
        content.set_stroke_color(ColorOperand::Space(&color, &[1.0]))?;
        content.set_line_width(Pt(LINE_WIDTH))?;
        let (width, height) = (self.width.0, self.height.0);
        let (near, far) = (self.mark_offset(), self.mark_offset() + LENGTH);
        let mut line = |from: (f64, f64), to: (f64, f64)| {
            content.move_to(Pt(from.0), Pt(from.1))?;
            content.line_to(Pt(to.0), Pt(to.1))
        };
        if self.marks.crop {
            for x in [0.0, width] {
                line((x, -far), (x, -near))?;
                line((x, height + near), (x, height + far))?;
            }
            for y in [0.0, height] {
                line((-far, y), (-near, y))?;
                line((width + near, y), (width + far, y))?;
            }
        }
        if self.marks.cross {
            let middle = (near + far) / 2.0;
            let centers =
                [(-middle, height / 2.0), (width + middle, height / 2.0), (width / 2.0, -middle), (width / 2.0, height + middle)];
            for (x, y) in centers {
                let arm = LENGTH / 2.0;
                line((x - arm, y), (x + arm, y))?;
                line((x, y - arm), (x, y + arm))?;
            }
            for (x, y) in centers {
                // a circle of four Bézier curves
                let radius = 0.3 * LENGTH;
                let handle = 0.552_284_75 * radius;
                let point = |(dx, dy): (f64, f64)| (Pt(x + dx), Pt(y + dy));
                let (start_x, start_y) = point((radius, 0.0));
                content.move_to(start_x, start_y)?;
                let (mut from, mut tangent) = ((radius, 0.0), (0.0, handle));
                for _ in 0..4 {
                    // a quarter further
                    let to = (-from.1, from.0);
                    let next = (-tangent.1, tangent.0);
                    let (x1, y1) = point((from.0 + tangent.0, from.1 + tangent.1));
                    let (x2, y2) = point((to.0 - next.0, to.1 - next.1));
                    let (x3, y3) = point(to);
                    content.curve_to(x1, y1, x2, y2, x3, y3)?;
                    (from, tangent) = (to, next);
                }
            }
        }
        content.stroke_path()?;
        content.restore_graphics_state()?;
        content.end_marked_content()
    }
}
