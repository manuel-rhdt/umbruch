//! Umbruch in the browser. A `Server` measures, lays out and renders documents with a shared
//! stylesheet. The standalone `render(html)` function renders an HTML document to PDF.
//!
//! The engine runs on the calling thread and reads no files: the fonts are built in and only
//! `data:` URIs load. Run it in a worker if the page must stay responsive while it renders.

use js_sys::{Array, Reflect, Uint8Array};
use serde_json::{Value, json};
#[cfg(feature = "png-output")]
use umbruch::LayoutOptions;
use umbruch::server::{Reply, dispatch};
use umbruch::{Document, DocumentKind, Engine, EngineConfig, RenderOptions};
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

/// Hands what is logged at `warn` or above to the engine call that is capturing warnings.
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
    static ENGINE: Engine = browser_engine().expect("the browser engine settings are fixed");
}

fn browser_engine() -> Result<Engine, umbruch::Error> {
    let _ = log::set_logger(&Warnings).map(|()| log::set_max_level(log::LevelFilter::Warn));
    Engine::new(EngineConfig { system_fonts: false, font_dirs: Vec::new(), resource_root: None })
}

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
export interface LayoutOptions {
    kind?: "html" | "xml";
    crop?: boolean;
    page?: { width: number; height: number };
}
export interface Selection {
    selector: string;
    attributes?: readonly string[];
    lines?: boolean;
}
export interface LayoutQuery extends LayoutOptions {
    ids?: readonly string[];
    dump?: boolean;
    select?: Selection;
}
export interface RenderOptions extends LayoutOptions {
    no_compression?: boolean;
    no_tags?: boolean;
    pdfa?: string;
    pdf_version?: "1.7" | "2.0";
    pdfua?: "2";
    pdfx?: "4";
}
export interface RenderResult {
    pages: number;
    page_size_pt: [number, number] | null;
    warnings: string[];
}
type BoxLength = number | null;
type BoxRect = Record<"x" | "y" | "width" | "height", BoxLength>;
type BoxEdges = Record<"top" | "right" | "bottom" | "left", BoxLength>;
export interface ElementBox {
    page: number;
    border_box: BoxRect;
    content_box: BoxRect;
    padding: BoxEdges;
    border: BoxEdges;
    margin: BoxEdges;
    background?: unknown;
}
export interface Place {
    page: number;
    x: number;
    y: number;
    width: number;
    height: number;
}
export interface Fragment extends Place {
    kind: "box" | "inline_box";
    continuation: boolean;
}
export interface PlacedElement {
    tag: string;
    attributes: Record<string, string>;
    fragments: Fragment[];
    lines?: Place[];
}
export interface LayoutResult {
    elements?: PlacedElement[];
    boxes?: Record<string, ElementBox>;
    missing_ids?: string[];
    dump?: unknown;
    missing_glyphs?: string;
    warnings: string[];
}
export type Probe = ({ text: string } | { markup: string }) & { css?: string };
export type Metrics = {
    width: number;
    ascent: number;
    descent: number;
    height: number;
    ink: { left: number; top: number; right: number; bottom: number } | null;
    missing_glyphs: string[];
} | { error: { code: string; message: string } };
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "LayoutQuery")]
    pub type JsLayoutQuery;
    #[wasm_bindgen(typescript_type = "RenderOptions")]
    pub type JsRenderOptions;
}

/// An in-process counterpart to Python's `umbruch.Server`.
#[wasm_bindgen]
pub struct Server {
    engine: Engine,
}

#[wasm_bindgen]
impl Server {
    /// Creates an engine with its own stylesheet and measurement cache.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<Server, JsValue> {
        browser_engine()
            .map(|engine| Server { engine })
            .map_err(|error| request_error(error.code(), error.message()))
    }

    /// Replaces the shared stylesheet and returns its warnings. An empty string clears it.
    #[wasm_bindgen(unchecked_return_type = "string[]")]
    pub fn set_stylesheet(&self, css: &str) -> Result<JsValue, JsValue> {
        let reply = self.run("set_stylesheet", json!({ "css": css }))?;
        to_js(&reply.result["warnings"])
    }

    /// Measures text or markup probes, returning a metric or an error for each probe.
    #[wasm_bindgen(unchecked_return_type = "Metrics[]")]
    pub fn measure(
        &self,
        #[wasm_bindgen(unchecked_param_type = "readonly Probe[]")] probes: JsValue,
    ) -> Result<JsValue, JsValue> {
        let probes = from_js(&probes, "probes")?;
        let reply = self.run("measure", json!({ "probes": probes }))?;
        to_js(&reply.result["metrics"])
    }

    /// Returns boxes by element ID and, if requested, the layout dump.
    #[wasm_bindgen(unchecked_return_type = "LayoutResult")]
    pub fn layout(
        &self,
        source: &str,
        options: Option<JsLayoutQuery>,
    ) -> Result<JsValue, JsValue> {
        let mut params = document_params(source, options.map(JsValue::from))?;
        let options = &params["options"];
        params["query"] = json!({
            "ids": options.get("ids").unwrap_or(&json!([])),
            "dump": options.get("dump"),
            "select": options.get("select"),
        });
        to_js(&self.run("layout", params)?.result)
    }

    /// Returns the render metadata and PDF bytes as `[result, pdf]`.
    #[wasm_bindgen(unchecked_return_type = "[RenderResult, Uint8Array]")]
    pub fn render(
        &self,
        source: &str,
        options: Option<JsRenderOptions>,
    ) -> Result<JsValue, JsValue> {
        let reply = self.run("render", document_params(source, options.map(JsValue::from))?)?;
        let result = Array::of2(&to_js(&reply.result)?, &Uint8Array::from(reply.attachment.as_slice()));
        Ok(result.into())
    }
}

impl Server {
    fn run(&self, op: &str, params: Value) -> Result<Reply, JsValue> {
        dispatch(&self.engine, op, &params).map_err(|error| request_error(error.code, &error.message))
    }
}

fn document_params(source: &str, options: Option<JsValue>) -> Result<Value, JsValue> {
    let options = match options {
        None => json!({}),
        Some(options) => from_js(&options, "options")?,
    };
    if !options.is_object() {
        return Err(request_error("bad_request", "`options` must be an object"));
    }
    if options.get("base_dir").is_some_and(|dir| !dir.is_null()) {
        return Err(request_error("bad_request", "`base_dir` is unavailable in the browser"));
    }
    Ok(json!({
        "document": { "source": source, "kind": options.get("kind").unwrap_or(&json!("html")) },
        "options": options,
    }))
}

fn from_js(value: &JsValue, name: &str) -> Result<Value, JsValue> {
    let json = js_sys::JSON::stringify(value)
        .ok()
        .and_then(|json| json.as_string())
        .and_then(|json| serde_json::from_str(&json).ok());
    json.ok_or_else(|| request_error("bad_request", &format!("`{name}` must be JSON serializable")))
}

fn to_js(value: &Value) -> Result<JsValue, JsValue> {
    js_sys::JSON::parse(&value.to_string())
}

fn request_error(code: &str, message: &str) -> JsValue {
    let error = js_sys::Error::new(message);
    let _ = Reflect::set(&error, &JsValue::from_str("code"), &JsValue::from_str(code));
    error.into()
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
/// default of 96. Experimental, like the executable's PNG output; it does not throw for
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

#[cfg(feature = "gpu-output")]
mod gpu {
    use std::ptr::NonNull;
    use std::sync::Arc;

    use anyrender::WindowRenderer;
    use anyrender_vello_gpu::VelloGpuWebGlWindowRenderer;
    use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, WebCanvasWindowHandle, WindowHandle};
    use umbruch::engine::LayoutResult;
    use umbruch::layout::query::QueryOptions;
    use wasm_bindgen::prelude::*;
    use web_sys::HtmlCanvasElement;

    use umbruch::LayoutOptions;

    use super::{ENGINE, Document, DocumentKind};

    /// The canvas as a raw window handle, which is what the AnyRender WebGL renderer takes.
    struct Canvas(JsValue);

    impl HasWindowHandle for Canvas {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let object = NonNull::from(&self.0).cast();
            // SAFETY: `object` points to a `JsValue` that lives as long as `self`.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::WebCanvas(WebCanvasWindowHandle::new(object))) })
        }
    }

    impl HasDisplayHandle for Canvas {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::web())
        }
    }

    /// Paints the pages of a document onto a WebGL2 canvas with Vello GPU, with no PDF in between.
    ///
    /// The renderer needs an `HtmlCanvasElement`, so this runs on the main thread: the layout in
    /// `load` blocks the page. One viewer owns one WebGL context. To show many pages, render each
    /// into the viewer's canvas and copy it with `drawImage` before the next `render_page`.
    #[wasm_bindgen]
    pub struct GpuViewer {
        renderer: VelloGpuWebGlWindowRenderer,
        /// The laid out document, with its pages collected: it stays alive so that it can be queried.
        layout: Option<LayoutResult>,
        log: String,
    }

    impl GpuViewer {
        fn page(&self, index: usize) -> Result<&umbruch::display_list::PrintPage, JsError> {
            let pages = self.layout.as_ref().and_then(LayoutResult::pages).ok_or_else(|| JsError::new("no document is loaded"))?;
            pages.pages.get(index).ok_or_else(|| JsError::new("no such page"))
        }

        fn paint(&mut self, index: usize, scale: f64, x: f64, y: f64, width: u32, height: u32) -> Result<(), JsError> {
            if !self.renderer.is_active() {
                return Err(JsError::new("the renderer is not ready"));
            }
            if !(scale > 0.0 && scale.is_finite()) {
                return Err(JsError::new("the scale must be greater than zero"));
            }
            let pages = self.layout.as_ref().and_then(LayoutResult::pages).ok_or_else(|| JsError::new("no document is loaded"))?;
            let page = pages.pages.get(index).ok_or_else(|| JsError::new("no such page"))?;
            self.renderer.set_size(width, height);
            let transform = kurbo::Affine::translate((-x, -y)) * kurbo::Affine::scale(scale);
            let mut error = None;
            self.renderer.render(|scene| {
                error = umbruch::paint::paint_page(page, scene, &pages.font_map, transform).err();
            });
            match error {
                Some(error) => Err(JsError::new(&error.to_string())),
                None => Ok(()),
            }
        }
    }

    #[wasm_bindgen]
    impl GpuViewer {
        /// Starts compiling the shaders for `canvas`; call `ready` until it is true.
        #[wasm_bindgen(constructor)]
        pub fn new(canvas: HtmlCanvasElement) -> GpuViewer {
            let mut renderer = VelloGpuWebGlWindowRenderer::new();
            renderer.resume(Arc::new(Canvas(canvas.into())), 1, 1, || {});
            GpuViewer { renderer, layout: None, log: String::new() }
        }

        /// True once the shaders are compiled and `render_page` draws.
        pub fn ready(&mut self) -> bool {
            self.renderer.complete_resume()
        }

        /// Lays out an HTML document and returns the number of pages. Throws if it cannot.
        pub fn load(&mut self, html: &str) -> Result<usize, JsError> {
            let document = Document::new(html, DocumentKind::Html);
            let options = LayoutOptions::default();
            let (warnings, result) = umbruch::engine::capture_warnings(|| {
                ENGINE.with(|engine| {
                    let mut layout = engine.layout(&document, &options)?;
                    layout.print_pages();
                    Ok(layout)
                })
            });
            self.log = warnings.join("\n");
            let layout: LayoutResult = result.map_err(|error: umbruch::Error| JsError::new(&error.to_string()))?;
            let count = layout.pages().map_or(0, |pages| pages.pages.len());
            self.layout = Some(layout);
            Ok(count)
        }

        /// The warnings of the last `load`, one per line.
        #[wasm_bindgen(getter)]
        pub fn log(&self) -> String {
            self.log.clone()
        }

        /// The elements of the loaded document that match the CSS `selector`, in document order, and
        /// where their boxes were put: `{tag, attributes, fragments, lines?}` for each, positions in CSS
        /// pixels from the top left of a page (see `Server.layout` with `query.select`, which returns
        /// the same). `attributes` names the attributes whose values are wanted. The document can carry
        /// a `data-` attribute for the caller and select on it, with no `id` that would show up in a PDF.
        pub fn query(&self, selector: &str, attributes: Vec<String>, lines: bool) -> Result<JsValue, JsError> {
            let layout = self.layout.as_ref().ok_or_else(|| JsError::new("no document is loaded"))?;
            let found = layout.query(selector, &QueryOptions { attributes, lines }).map_err(|error| JsError::new(&error.to_string()))?;
            let json = serde_json::to_string(&found).map_err(|error| JsError::new(&error.to_string()))?;
            js_sys::JSON::parse(&json).map_err(|_| JsError::new("the result is not JSON"))
        }

        /// The loaded document as a PDF, made from the layout that is already there: nothing is laid
        /// out again, and the pages can still be painted (and written again) afterwards.
        pub fn pdf(&mut self) -> Result<Vec<u8>, JsError> {
            let layout = self.layout.as_mut().ok_or_else(|| JsError::new("no document is loaded"))?;
            let mut pdf = Vec::new();
            layout
                .write_pdf(&umbruch::engine::RenderOptions::default(), &mut pdf)
                .map_err(|error| JsError::new(&error.to_string()))?;
            Ok(pdf)
        }

        /// `[width, height]` of a page in CSS pixels (96 per inch).
        pub fn page_size(&self, index: usize) -> Result<Vec<f32>, JsError> {
            let page = self.page(index)?;
            Ok(vec![page.width.to_px(), page.height.to_px()])
        }

        /// Draws a page at `scale` (device pixels per CSS pixel) onto the canvas, resizing it to fit,
        /// and returns the canvas size in device pixels as `[width, height]`.
        pub fn render_page(&mut self, index: usize, scale: f64) -> Result<Vec<u32>, JsError> {
            let page = self.page(index)?;
            let size = |length: f32| (f64::from(length) * scale).ceil().clamp(1.0, f64::from(u16::MAX)) as u32;
            let (width, height) = (size(page.width.to_px()), size(page.height.to_px()));
            self.paint(index, scale, 0.0, 0.0, width, height)?;
            Ok(vec![width, height])
        }

        /// Draws a `width` x `height` rectangle of a page onto the canvas, resizing it to that. `scale`
        /// is device pixels per CSS pixel, and (`x`, `y`) is the top left corner of the rectangle in
        /// device pixels from the top left of the page. This is how a page is shown far zoomed in: the
        /// whole page would be larger than a canvas can be, and only part of it is in view. A rectangle
        /// larger than the browser's drawing buffer limit (often 4096 or 16384) is cut by the browser.
        pub fn render_region(&mut self, index: usize, scale: f64, x: f64, y: f64, width: u32, height: u32) -> Result<(), JsError> {
            self.page(index)?;
            if !(1..=u32::from(u16::MAX)).contains(&width) || !(1..=u32::from(u16::MAX)).contains(&height) {
                return Err(JsError::new("the region must be between 1 and 65535 pixels on each side"));
            }
            self.paint(index, scale, x, y, width, height)
        }
    }
}

#[cfg(feature = "gpu-output")]
pub use gpu::GpuViewer;
