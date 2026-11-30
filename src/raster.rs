//! Experimental PNG output through AnyRender's Vello CPU backend.

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use kurbo::Affine;

use crate::display_list::{PrintPages, Rect as PageRect};
use crate::engine::{Error, Result};
use crate::paint::{MAX_PIXELS, paint_page};
use crate::style::properties::computed::PixelLength;

pub(crate) fn render_png(
    pages: PrintPages,
    number: usize,
    crop: bool,
    dpi: u32,
) -> Result<Vec<u8>> {
    let count = pages.pages.len();
    let page = number
        .checked_sub(1)
        .and_then(|index| pages.pages.get(index))
        .ok_or_else(|| {
            Error::BadRequest(format!("PNG page {number} is out of range ({count} pages)"))
        })?;
    if dpi == 0 {
        return Err(Error::BadRequest(
            "PNG resolution must be greater than zero".into(),
        ));
    }

    let bounds = if crop {
        page.content_rect
    } else {
        PageRect {
            width: page.width,
            height: page.height,
            ..PageRect::default()
        }
    };
    let scale = f64::from(dpi) / 96.0;
    let dimension = |length: PixelLength| {
        let pixels = (f64::from(length.0) * scale).ceil();
        (0.0..=f64::from(u16::MAX))
            .contains(&pixels)
            .then_some(pixels.max(1.0) as u16)
    };
    let too_large = || Error::BadRequest("PNG page exceeds the raster backend's size limit".into());
    let width = dimension(bounds.width).ok_or_else(too_large)?;
    let height = dimension(bounds.height).ok_or_else(too_large)?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(too_large());
    }

    let transform =
        Affine::scale(scale) * Affine::translate((-f64::from(bounds.x.0), -f64::from(bounds.y.0)));
    let mut renderer = VelloCpuImageRenderer::new(u32::from(width), u32::from(height));
    let mut pixels = Vec::new();
    let mut result = Ok(());
    renderer.render_to_vec(
        |scene| result = paint_page(page, scene, &pages.font_map, transform),
        &mut pixels,
    );
    result?;
    // The CPU backend writes premultiplied RGBA. PNG stores straight alpha.
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, u32::from(width), u32::from(height));
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let pixels_per_meter = (f64::from(dpi) / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: pixels_per_meter,
        yppu: pixels_per_meter,
        unit: png::Unit::Meter,
    }));
    let encode = || -> std::result::Result<(), png::EncodingError> {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&pixels)?;
        writer.finish()
    };
    encode().map_err(|error| Error::Render(format!("could not encode PNG: {error}")))?;
    Ok(bytes)
}
