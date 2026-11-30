//! Umbruch in the browser. `render(html)` lays an HTML document out and writes it as a PDF; the
//! warnings of the document (unknown CSS, missing glyphs, ...) come back with it.
//!
//! The engine runs on the calling thread and reads no files: the fonts are built in and only
//! `data:` URIs load. Run it in a worker if the page must stay responsive while it renders.

use umbruch::{Document, DocumentKind, Engine, EngineConfig, RenderOptions};
#[cfg(feature = "png-output")]
use umbruch::LayoutOptions;
use wasm_bindgen::prelude::*;

/// What `render` returns: either the PDF, or the reason there is none. `log` holds the warnings
/// in both cases.
#[wasm_bindgen]
pub struct Rendered {
    pdf: Option<Vec<u8>>,
    pages: usize,
    log: String,
    error: Option<String>,
}

#[wasm_bindgen]
impl Rendered {
    /// The PDF, or `undefined` if the document could not be rendered.
    #[wasm_bindgen(getter)]
    pub fn pdf(&self) -> Option<Vec<u8>> {
        self.pdf.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn pages(&self) -> usize {
        self.pages
    }

    /// One line per warning.
    #[wasm_bindgen(getter)]
    pub fn log(&self) -> String {
        self.log.clone()
    }

    /// Why there is no PDF.
    #[wasm_bindgen(getter)]
    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }
}

/// Hands what is logged at `warn` or above to the render call that is running (the others are
/// dropped: there is nobody to read them).
struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            umbruch::engine::note_warning(format!("[{} {}] {}", record.level(), record.target(), record.args()));
        }
    }
    fn flush(&self) {}
}

thread_local! {
    static ENGINE: Engine = {
        let _ = log::set_logger(&Warnings).map(|()| log::set_max_level(log::LevelFilter::Warn));
        Engine::new(EngineConfig { system_fonts: false, font_dirs: Vec::new(), resource_root: None })
            .expect("the engine is set up once")
    };
}

/// Called once by the generated glue: a panic in Rust shows up in the browser console with its
/// message instead of as `unreachable`.
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| wasm_bindgen::throw_str(&info.to_string())));
}

/// Renders an HTML document to a PDF. It does not throw for a document that cannot be rendered:
/// look at `error` of the result.
#[wasm_bindgen]
pub fn render(html: &str) -> Rendered {
    let document = Document::new(html, DocumentKind::Html);
    let options = RenderOptions::default();
    match ENGINE.with(|engine| engine.render(&document, &options)) {
        Ok(rendered) => Rendered {
            pdf: Some(rendered.pdf),
            pages: rendered.pages,
            log: rendered.warnings.join("\n"),
            error: None,
        },
        Err(error) => Rendered { pdf: None, pages: 0, log: String::new(), error: Some(error.to_string()) },
    }
}

/// What `render_png` returns: the PNG of one page, or the reason there is none. `log` holds the
/// warnings in both cases.
#[cfg(feature = "png-output")]
#[wasm_bindgen]
pub struct RenderedPng {
    png: Option<Vec<u8>>,
    log: String,
    error: Option<String>,
}

#[cfg(feature = "png-output")]
#[wasm_bindgen]
impl RenderedPng {
    /// The PNG, or `undefined` if the page could not be rendered.
    #[wasm_bindgen(getter)]
    pub fn png(&self) -> Option<Vec<u8>> {
        self.png.clone()
    }

    /// One line per warning.
    #[wasm_bindgen(getter)]
    pub fn log(&self) -> String {
        self.log.clone()
    }

    /// Why there is no PNG.
    #[wasm_bindgen(getter)]
    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }
}

/// Renders one page of an HTML document (numbered from one) as a PNG at `dpi`, 0 meaning the
/// default of 96. Experimental, like the `--png-page` flag of the executable; it does not throw for
/// a document that cannot be rendered: look at `error` of the result.
#[cfg(feature = "png-output")]
#[wasm_bindgen]
pub fn render_png(html: &str, page: usize, dpi: u32) -> RenderedPng {
    let document = Document::new(html, DocumentKind::Html);
    let options = LayoutOptions::default();
    let dpi = if dpi == 0 { 96 } else { dpi };
    let (warnings, result) = umbruch::engine::capture_warnings(|| {
        ENGINE.with(|engine| engine.layout(&document, &options).and_then(|layout| layout.into_png(page, dpi)))
    });
    match result {
        Ok(png) => RenderedPng { png: Some(png), log: warnings.join("\n"), error: None },
        Err(error) => RenderedPng { png: None, log: warnings.join("\n"), error: Some(error.to_string()) },
    }
}

/// Size probe only: decodes whatever the `image` crate recognizes.
#[cfg(feature = "probe")]
#[wasm_bindgen]
pub fn probe(data: &[u8]) -> u32 {
    let reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().unwrap();
    let img = reader.decode().unwrap();
    img.to_rgba8().as_raw().iter().map(|b| u32::from(*b)).sum()
}
