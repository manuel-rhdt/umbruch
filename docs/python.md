# Python

`pip install umbruch` installs the executable and a small Python API on top of it, which talks
to one long-lived `umbruch --serve` process.

```python
import umbruch

umbruch.HTML("<h1>Hello</h1>").write_pdf("hello.pdf")      # to a path or a binary file object
pdf = umbruch.HTML(filename="report.html").write_pdf()     # bytes
rendered = umbruch.HTML(html_string).render(pdfa="2b")     # rendered.pdf, .pages, .page_size_pt, .warnings
page = umbruch.HTML(html_string).render_png(dpi=144)       # page.png, .width_px, .height_px, .page_number
```

The documents are rendered by one long-lived `umbruch --serve` process that starts with the first
request, is started again if it dies, and is stopped at exit, so there is no process per document.
Make a `umbruch.Server(system_fonts=False, font_dirs=[...], resource_root=...)` for other settings
and pass it as `HTML(..., server=server)`; use one server per worker to render in parallel (a server
answers one request at a time). `HTML.render` takes `crop`, `pdfa`, `pdf_version`, `pdfua`, `pdfx`, `tags` and `compress`; the page
size comes from the `@page` rules of the document. `HTML.layout(ids)` returns the boxes of elements,
and `Server.measure(probes)` measures text. `HTML.render_png(page_number, dpi, crop)` renders one page
through the raster path (see *Experimental PNG output*) as a `RenderedPng`, which has `png`,
`width_px`, `height_px`, `page_number`, `dpi` and `warnings`. Errors are `umbruch.Error`, with the
`code` of the protocol.
A relative image path is taken from `base_dir` (the directory of the file, or the current directory
for a string). `$UMBRUCH` overrides the executable.

`Server.set_stylesheet(css)` sends a style sheet once (`@font-face` rules, say) that the server remembers: it
applies to every later `render`, `layout` and `measure`, before the style sheets of the document (which win
ties), until another call replaces it (`""` removes it). Replacing it also drops the cached measurements. A
restarted process is sent the style sheet again. Over `--serve` this is the op `set_stylesheet` (`{css,
base_dir?}`), announced by the capability `stylesheet`.
