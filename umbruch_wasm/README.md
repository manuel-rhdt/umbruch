# umbruch_wasm

Umbruch runs entirely in the browser. The WASM `Server` exposes the same document operations as
Python's `umbruch.Server`. Pass keyword options in a JavaScript object.

```js
import init, { Server } from "./umbruch_wasm.js";

await init();
const server = new Server();
try {
    const html = '<!DOCTYPE html><h1 id="title">Hello</h1>';
    server.set_stylesheet("h1 { color: navy }");
    const [metrics] = server.measure([{ text: "Hello", css: "font-size: 24px" }]);
    const layout = server.layout(html, { ids: ["title"] });
    const [result, pdf] = server.render(html);
    const file = new Blob([pdf], { type: "application/pdf" });
} finally {
    server.free();
}
```

- `set_stylesheet(css)` returns CSS warnings. The stylesheet applies to later calls on that
  instance until replaced. Pass an empty string to clear it.
- `measure(probes)` returns one metric or `{ error: { code, message } }` per text or markup probe.
- `layout(source, options?)` accepts `ids` and `dump` and returns layout data and a `warnings` array.
- `render(source, options?)` returns `[result, pdf]`. The result has `pages`, `page_size_pt` and
  `warnings`. The PDF is a `Uint8Array`. Render options also include `no_compression`, `no_tags`,
  `pdfa`, `pdf_version` (`"1.7"` or `"2.0"`) and `pdfua` (`"2"`). PDF/X is not available here, because
  it needs the date of the file, which the module does not know.

Both document methods accept `kind` (`"html"` by default, or `"xml"`), `crop` and
`page: { width, height }` in CSS pixels. Request failures throw a JavaScript `Error` with the
serve error `code` and `message`. Call `free()` when finished with the instance.

## Standalone PDF output

`render(html)` turns an HTML document into a PDF using the standalone engine.

```js
import init, { render } from "./umbruch_wasm.js";

await init();                       // fetches and compiles umbruch_wasm_bg.wasm
const result = render("<!DOCTYPE html><h1>Hello</h1>");
if (result.error) console.error(result.error, result.log);
else new Blob([result.pdf], { type: "application/pdf" });   // result.pages, result.log
```

`render` does not throw for a document that cannot be rendered; it returns `error`. `log` holds the
warnings (unknown CSS, missing glyphs, ...) as `[WARN module] message` lines.

What differs from the `umbruch` executable: there is no file system and no system fonts, so only the
built-in fonts are used and only `data:` URIs load (images, `@font-face`). The engine runs on the
calling thread and a render blocks it, so call it from a Web Worker to keep a page responsive.

The module is about 16 MB (6 MB with Brotli): the engine with TeX Gyre, the math fonts and DejaVu Sans.
The Noto fallback fonts for CJK, emoji and the other scripts are not built in, because they are 18 MB of what
would be a 32 MB module (19 MB with Brotli). Text in those scripts is not drawn (the log lists the missing
characters) unless the document brings a font with `@font-face` and a `data:` URI. Build with
`umbruch_wasm/build.sh --features embedded-fonts` (the cargo feature of the same name) to include them.

## PNG output (`render_png`)

The released package is built with the `png-output` feature, so it also paints a page as a PNG:

```js
import init, { render_png } from "./umbruch_wasm.js";

const image = render_png("<!DOCTYPE html><h1>Hello</h1>", 1, 144);   // page (from one), DPI
if (image.error) console.error(image.error, image.log);
else new Blob([image.png], { type: "image/png" });
```

`render_png` runs the layout like `render` and then the experimental Vello CPU raster backend, so it
is slower than the PDF path and inherits its gaps (see *Experimental PNG output* in the engine's
README). Build with `umbruch_wasm/build.sh --features png-output` to get it from source.

## Building

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
umbruch_wasm/build.sh               # -> umbruch_wasm/pkg
```

The release workflow publishes the package as `umbruch-wasm-<tag>.tar.gz` with every release; that
build passes `--features png-output`.
