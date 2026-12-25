//! The Gaussian blur of a rounded rectangle, computed from the formula and not by blurring pixels.

use super::Rect;
use crate::style::properties::computed::PixelLength;

/// The cumulative distribution of the normal distribution (the complementary error function of
/// Abramowitz and Stegun 7.1.26, with an error below 1.5e-7).
fn normal_cdf(x: f64) -> f64 {
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let tail = 0.5 * poly * (-z * z).exp();
    if x >= 0.0 { 1.0 - tail } else { tail }
}

/// A rounded rectangle under a Gaussian blur, which is what an outer `box-shadow` is.
#[derive(Debug, Clone, PartialEq)]
pub struct BlurredRect {
    pub rect: Rect,
    /// From the top left corner, clockwise. The radii fit into the rectangle.
    pub radii: [(PixelLength, PixelLength); 4],
    /// The standard deviation of the Gaussian, in pixels: more than zero.
    pub deviation: f32,
    /// How opaque it is where the blur does not reach (0 to 1).
    pub opacity: f32,
}

impl BlurredRect {
    /// How far out of the rectangle it is painted: to where 0.1% of the colour is left.
    pub fn reach(&self) -> f32 {
        3.0 * self.deviation
    }

    /// What to sample at points that are `pitch` apart: a blur that is much smaller falls between them.
    pub(crate) fn at_pitch(self, pitch: f64) -> Self {
        BlurredRect { deviation: self.deviation.max(pitch as f32 / 2.0), ..self }
    }

    /// The coverage (0 to 1, without the opacity) at every point of the grid of `xs` and `ys`, row by row. The top left
    /// corner of the rectangle is the origin of the points.
    ///
    /// A rectangle is the product of the integrals over its two sides. What a round corner lacks
    /// of it is integrated along the arc: over x in closed form, over y with the Gauss-Legendre
    /// rule in steps of the arc no longer than the deviation.
    pub(crate) fn coverage(&self, xs: &[f64], ys: &[f64]) -> Vec<f32> {
        let deviation = f64::from(self.deviation);
        let (width, height) = (f64::from(self.rect.width.to_px()), f64::from(self.rect.height.to_px()));
        let side = |at: f64, length: f64| normal_cdf(at / deviation) - normal_cdf((at - length) / deviation);
        let across: Vec<f64> = xs.iter().map(|&x| side(x, width)).collect();
        let mut values: Vec<f32> = Vec::with_capacity(xs.len() * ys.len());
        for &y in ys {
            let down = side(y, height);
            values.extend(across.iter().map(|across| (across * down) as f32));
        }

        // (the nodes in half of an interval of the length 2, and their weights)
        const NODES: [(f64, f64); 4] = [
            (-0.861_136_311_594_053, 0.347_854_845_137_454),
            (-0.339_981_043_584_856, 0.652_145_154_862_546),
            (0.339_981_043_584_856, 0.652_145_154_862_546),
            (0.861_136_311_594_053, 0.347_854_845_137_454),
        ];
        // further away than this a Gaussian is below 1e-6 of its maximum
        let reach = 5.3 * deviation;
        for (corner, &(rx, ry)) in self.radii.iter().enumerate() {
            let (rx, ry) = (f64::from(rx.to_px()), f64::from(ry.to_px()));
            if rx <= 0.0 || ry <= 0.0 {
                continue;
            }
            // the distances from the sides that meet in the corner, inwards
            let from_side: Vec<f64> = xs.iter().map(|&x| if matches!(corner, 1 | 2) { width - x } else { x }).collect();
            let from_top: Vec<f64> = ys.iter().map(|&y| if corner >= 2 { height - y } else { y }).collect();
            let inside: Vec<f64> = from_side.iter().map(|x| normal_cdf(x / deviation)).collect();
            let mut lacking = vec![0.0_f32; xs.len()];
            let steps = (std::f64::consts::FRAC_PI_2 * rx.max(ry) / deviation).ceil().max(2.0);
            let half = std::f64::consts::FRAC_PI_4 / steps;
            for step in 0..steps as usize {
                for (node, weight) in NODES {
                    let angle = half * (2.0 * step as f64 + 1.0 + node);
                    // the row at `dy` from the side starts `dx` inside of the corner
                    let (dx, dy) = (rx * (1.0 - angle.cos()), ry * (1.0 - angle.sin()));
                    let near = |distance: f64| (distance - dy).abs() < reach;
                    if !from_top.iter().any(|&y| near(y)) {
                        continue;
                    }
                    let weight = weight * half * ry * angle.cos()
                        / (deviation * (2.0 * std::f64::consts::PI).sqrt());
                    for ((lacking, x), inside) in lacking.iter_mut().zip(&from_side).zip(&inside) {
                        let beyond = x - dx;
                        *lacking = if beyond > reach {
                            0.0
                        } else if beyond < -reach {
                            (weight * inside) as f32
                        } else {
                            (weight * (inside - normal_cdf(beyond / deviation))) as f32
                        };
                    }
                    for (row, &y) in values.chunks_exact_mut(xs.len()).zip(&from_top) {
                        if near(y) {
                            let gauss = (-0.5 * ((y - dy) / deviation).powi(2)).exp() as f32;
                            row.iter_mut().zip(&lacking).for_each(|(value, lacking)| *value -= gauss * lacking);
                        }
                    }
                }
            }
        }
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blurred(width: f32, height: f32, radii: [(f32, f32); 4], deviation: f32) -> BlurredRect {
        let rect = Rect { width: PixelLength(width), height: PixelLength(height), ..Rect::default() };
        BlurredRect { rect, radii: radii.map(|(rx, ry)| (PixelLength(rx), PixelLength(ry))), deviation, opacity: 1.0 }
    }

    fn grid(from: f64, to: f64, count: usize) -> Vec<f64> {
        (0..count).map(|i| from + (to - from) * (i as f64 + 0.5) / count as f64).collect()
    }

    /// The definition: the integral of the Gaussian over the points inside of the shape.
    fn by_sums(shape: &BlurredRect, x: f64, y: f64) -> f64 {
        const COUNT: usize = 800;
        let (width, height) = (f64::from(shape.rect.width.to_px()), f64::from(shape.rect.height.to_px()));
        let deviation = f64::from(shape.deviation);
        let radii = shape.radii.map(|(rx, ry)| (f64::from(rx.to_px()), f64::from(ry.to_px())));
        let (xs, ys) = (grid(0.0, width, COUNT), grid(0.0, height, COUNT));
        let inside = |px: f64, py: f64| {
            let corners = [(px, py), (width - px, py), (width - px, height - py), (px, height - py)];
            corners.iter().zip(radii).all(|(&(dx, dy), (rx, ry))| {
                dx >= rx || dy >= ry || ((rx - dx) / rx).powi(2) + ((ry - dy) / ry).powi(2) <= 1.0
            })
        };
        let gauss = |d: f64| (-0.5 * (d / deviation).powi(2)).exp();
        let mut sum = 0.0;
        for &py in &ys {
            sum += gauss(py - y) * xs.iter().filter(|&&px| inside(px, py)).map(|px| gauss(px - x)).sum::<f64>();
        }
        sum * width * height / (COUNT * COUNT) as f64
            / (2.0 * std::f64::consts::PI * deviation * deviation)
    }

    #[test]
    fn the_coverage_is_the_integral_of_the_gaussian() {
        let radii = [(14.0, 9.0), (0.0, 0.0), (20.0, 20.0), (3.0, 12.0)];
        // a blur that is small next to the corners, one like them, and one larger than the shape
        for deviation in [2.0, 8.0, 40.0] {
            let shape = blurred(60.0, 40.0, radii, deviation);
            let (xs, ys) = ([-4.0, 1.0, 5.0, 30.0, 52.0, 59.0], [-3.0, 2.0, 20.0, 33.0, 39.0]);
            let values = shape.coverage(&xs, &ys);
            for (row, &y) in ys.iter().enumerate() {
                for (column, &x) in xs.iter().enumerate() {
                    let (value, expected) = (f64::from(values[row * xs.len() + column]), by_sums(&shape, x, y));
                    assert!((value - expected).abs() < 1e-3, "{deviation} at {x}, {y}: {value} and not {expected}");
                }
            }
        }
    }

    #[test]
    fn the_coverage_stays_between_nothing_and_all() {
        for (radius, deviation) in [(0.0, 5.0), (20.0, 0.125), (20.0, 1.0), (20.0, 60.0)] {
            let shape = blurred(40.0, 40.0, [(radius, radius); 4], deviation);
            let at = grid(-3.0 * f64::from(deviation), 40.0 + 3.0 * f64::from(deviation), 97);
            for value in shape.coverage(&at, &at) {
                assert!((-1e-5..=1.0 + 1e-5).contains(&value), "{radius}, {deviation}: {value}");
            }
        }
    }
}
