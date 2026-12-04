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
export interface LayoutQuery extends LayoutOptions {
    ids?: readonly string[];
    dump?: boolean;
}
export interface RenderOptions extends LayoutOptions {
    no_compression?: boolean;
    no_tags?: boolean;
    pdfa?: string;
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
export interface LayoutResult {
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
