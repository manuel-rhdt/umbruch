//! `umbruch --serve` (see `umbruch::server`) and the library entry point.
use crate::common;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use assert_cmd::prelude::*;
use serde_json::{Value, json};

struct Server {
    child: Child,
    stdout: BufReader<std::process::ChildStdout>,
}

fn frame(value: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(value).unwrap();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend(body);
    out
}

struct Response {
    json: Value,
    attachment: Vec<u8>,
}

impl Server {
    fn start() -> Server {
        let mut command = Command::cargo_bin("umbruch").unwrap();
        command.args(["--serve", "--no-system-fonts"]).env("SOURCE_DATE_EPOCH", common::SOURCE_DATE_EPOCH);
        Server::spawn(command)
    }

    fn spawn(mut command: Command) -> Server {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Server { child, stdout }
    }

    fn send_raw(&mut self, bytes: &[u8]) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    fn send(&mut self, id: impl Into<Value>, op: &str, params: Value) {
        self.send_raw(&frame(&json!({"id": id.into(), "op": op, "params": params})));
    }

    fn receive(&mut self) -> Option<Response> {
        let mut length = None;
        loop {
            let mut line = String::new();
            if self.stdout.read_line(&mut line).unwrap() == 0 {
                return None;
            }
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length:") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; length.expect("a Content-Length header")];
        self.stdout.read_exact(&mut body).unwrap();
        let json: Value = serde_json::from_slice(&body).unwrap();
        let mut attachment = Vec::new();
        if let Some(n) = json["result"]["attachment_length"].as_u64() {
            attachment = vec![0; n as usize];
            self.stdout.read_exact(&mut attachment).unwrap();
        }
        Some(Response { json, attachment })
    }

    fn call(&mut self, id: i64, op: &str, params: Value) -> Response {
        self.send(id, op, params);
        let response = self.receive().expect("a response");
        assert_eq!(response.json["id"], json!(id));
        response
    }

    fn finish(mut self) -> i32 {
        drop(self.child.stdin.take());
        self.child.wait().unwrap().code().unwrap()
    }
}

fn document(name: &str) -> (String, Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/documents").join(name);
    let source = std::fs::read_to_string(&path).unwrap();
    let kind = if name.ends_with(".svg") { "xml" } else { "html" };
    let dir = path.parent().unwrap().to_str().unwrap().to_owned();
    (path.to_str().unwrap().to_owned(), json!({"source": source, "kind": kind, "base_dir": dir}))
}

fn cli(input: &str, args: &[&str]) -> Vec<u8> {
    cli_at(common::SOURCE_DATE_EPOCH, input, args)
}

/// What the CLI writes with the date `epoch`.
fn cli_at(epoch: &str, input: &str, args: &[&str]) -> Vec<u8> {
    // (the tests run in parallel threads of one process)
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let output = crate::common::tmp_dir(module_path!()).join(format!("server-cli-{}-{n}.pdf", std::process::id()));
    let mut cmd = common::umbruch().unwrap();
    cmd.env("SOURCE_DATE_EPOCH", epoch).args(args).arg(input).arg(&output);
    cmd.assert().success();
    let bytes = std::fs::read(&output).unwrap();
    std::fs::remove_file(&output).ok();
    bytes
}

#[test]
fn hello_and_shutdown() {
    let mut server = Server::start();
    let hello = server.call(1, "hello", json!({"protocol": 1}));
    assert_eq!(hello.json["ok"], json!(true));
    assert_eq!(hello.json["result"]["protocol"], json!(1));
    assert_eq!(hello.json["result"]["fonts"]["system_fonts"], json!(false));
    let caps = hello.json["result"]["capabilities"].as_array().unwrap();
    assert!(caps.contains(&json!("render")) && caps.contains(&json!("layout")));
    assert!(caps.contains(&json!("mesh_gouraud")));
    server.call(2, "shutdown", json!({}));
    assert!(server.receive().is_none());
    assert_eq!(server.finish(), 0);
}

#[test]
fn string_ids_are_echoed_and_requests_can_be_pipelined() {
    let mut server = Server::start();
    server.send("a", "hello", json!({}));
    server.send(7, "hello", json!({}));
    server.send("c", "nope", json!({}));
    assert_eq!(server.receive().unwrap().json["id"], json!("a"));
    assert_eq!(server.receive().unwrap().json["id"], json!(7));
    let last = server.receive().unwrap().json;
    assert_eq!(last["id"], json!("c"));
    assert_eq!(last["error"]["code"], json!("unsupported_op"));
    assert_eq!(server.finish(), 0);
}

#[test]
fn render_is_byte_identical_to_the_cli() {
    let mut server = Server::start();
    for name in ["loremipsum.html", "flexbox.html", "gaussian_integral.html"] {
        let (path, doc) = document(name);
        let response = server.call(1, "render", json!({"document": doc}));
        assert_eq!(response.json["ok"], json!(true), "{name}: {}", response.json);
        assert!(response.attachment.starts_with(b"%PDF-"));
        assert_eq!(response.attachment.len() as u64, response.json["result"]["attachment_length"].as_u64().unwrap());
        assert!(response.attachment == cli(&path, &[]), "{name}: the PDF differs from the CLI's");
    }
    // the options of the CLI
    let (path, doc) = document("loremipsum.html");
    let response = server.call(
        2,
        "render",
        json!({"document": doc, "options": {"crop": true, "no_compression": true, "no_tags": true}}),
    );
    assert!(response.attachment == cli(&path, &["--crop", "--no-compression", "--no-tags"]));
    assert_eq!(server.finish(), 0);
}

/// The CLI writes page 1 to `NAME-1.png`.
#[cfg(feature = "png-output")]
fn cli_png(input: &str, args: &[&str]) -> Vec<u8> {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let output = crate::common::tmp_dir(module_path!()).join(format!("server-cli-png-{}-{n}.png", std::process::id()));
    common::umbruch().unwrap().args(args).arg(input).arg(&output).assert().success();
    let mut name = output.file_stem().unwrap().to_os_string();
    name.push("-1.png");
    let path = output.with_file_name(name);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).ok();
    bytes
}

/// The width and height of a PNG: the 8-byte signature, a 4-byte length and `IHDR` come first.
#[cfg(feature = "png-output")]
fn png_size(png: &[u8]) -> (u32, u32) {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (number(16), number(20))
}

#[cfg(feature = "png-output")]
#[test]
fn render_png_is_byte_identical_to_the_cli() {
    let mut server = Server::start();
    let hello = server.call(1, "hello", json!({}));
    let caps = hello.json["result"]["capabilities"].as_array().unwrap();
    assert!(caps.contains(&json!("png")), "hello does not offer png: {}", hello.json);
    for (name, options, args, dpi) in [
        ("loremipsum.html", json!({}), Vec::new(), 96),
        ("flexbox.html", json!({"dpi": 150}), vec!["--png-dpi", "150"], 150),
        ("loremipsum.html", json!({"crop": true, "dpi": 72}), vec!["--crop", "--png-dpi", "72"], 72),
    ] {
        let (path, doc) = document(name);
        let response = server.call(2, "render_png", json!({"document": doc, "options": options}));
        assert_eq!(response.json["ok"], json!(true), "{name}: {}", response.json);
        let result = &response.json["result"];
        assert_eq!(result["page_number"], json!(1), "{name}");
        assert_eq!(result["dpi"], json!(dpi), "{name}");
        let mut args = args;
        args.extend(["--pages", "1"]);
        let from_cli = cli_png(&path, &args);
        let (width, height) = png_size(&from_cli);
        assert_eq!(result["width_px"], json!(width), "{name}");
        assert_eq!(result["height_px"], json!(height), "{name}");
        assert_eq!(png_size(&response.attachment), (width, height), "{name}");
        assert!(response.attachment == from_cli, "{name}: the PNG differs from the CLI's");
    }
    // a page that the document does not have, and a resolution of zero
    let (_, doc) = document("loremipsum.html");
    let response = server.call(9, "render_png", json!({"document": doc, "options": {"page_number": 7}}));
    assert_eq!(response.json["ok"], json!(false), "{}", response.json);
    assert_eq!(response.json["error"]["code"], json!("bad_request"));
    assert!(response.json["error"]["message"].as_str().unwrap().contains("out of range"), "{}", response.json);
    let response = server.call(10, "render_png", json!({"document": doc, "options": {"dpi": 0}}));
    assert_eq!(response.json["error"]["code"], json!("bad_request"), "{}", response.json);
    assert_eq!(server.finish(), 0);
}

#[test]
fn layout_dump_is_the_json_of_dump_layout() {
    let (path, doc) = document("flexbox.html");
    let mut server = Server::start();
    let response = server.call(1, "layout", json!({"document": doc, "query": {"dump": true}}));
    let dump_file = crate::common::tmp_dir(module_path!()).join(format!("server-dump-{}.json", std::process::id()));
    let pdf_file = dump_file.with_extension("pdf");
    common::umbruch().unwrap().args(["--dump-layout"]).arg(&dump_file).arg(&path).arg(&pdf_file).assert().success();
    let expected: Value = serde_json::from_slice(&std::fs::read(&dump_file).unwrap()).unwrap();
    assert_eq!(response.json["result"]["dump"], expected);
    std::fs::remove_file(dump_file).ok();
    std::fs::remove_file(pdf_file).ok();
    server.finish();
}

#[test]
fn layout_boxes_of_elements_by_id() {
    let html = r#"<html><body style="margin:0"><div id="a" style="width:100px;height:50px;padding:5px;margin:10px">x</div></body></html>"#;
    let mut server = Server::start();
    let response = server.call(
        1,
        "layout",
        json!({"document": {"source": html, "kind": "html"}, "options": {"page": {"width": 400, "height": 300}},
               "query": {"ids": ["a", "missing"]}}),
    );
    let result = &response.json["result"];
    assert_eq!(result["missing_ids"], json!(["missing"]));
    let a = &result["boxes"]["a"];
    assert_eq!(a["content_box"]["width"].as_f64(), Some(100.0));
    assert_eq!(a["border_box"]["width"].as_f64(), Some(110.0));
    assert_eq!(a["padding"]["left"].as_f64(), Some(5.0));
    assert_eq!(a["margin"]["top"].as_f64(), Some(10.0));
    assert_eq!(a["page"], json!(0));
    server.finish();
}

#[test]
fn layout_selects_elements_by_css_selector_with_their_fragments() {
    let long = "Lorem ipsum dolor sit amet consectetur adipiscing elit. ".repeat(60);
    let html = format!(
        r#"<html><head><style>@page {{ size: 300px 200px; margin: 20px }} body {{ margin: 0; font-size: 12px }}</style></head><body><h1 data-line="0">T</h1><p data-line="2">{long}</p><p>x</p></body></html>"#
    );
    let mut server = Server::start();
    let response = server.call(
        1,
        "layout",
        json!({"document": {"source": html, "kind": "html"}, "options": {"page": {"width": 300, "height": 200}},
               "query": {"select": {"selector": "[data-line]", "attributes": ["data-line"], "lines": true}}}),
    );
    let result = &response.json["result"];
    let elements = result["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 2);
    assert_eq!(elements[0]["attributes"]["data-line"], "0");
    assert_eq!(elements[1]["attributes"]["data-line"], "2");
    assert!(elements[1]["fragments"].as_array().unwrap().len() >= 5, "one fragment per page");
    assert!(elements[1]["lines"].as_array().unwrap().len() > 20);
    // asking only for a selection leaves the boxes by id out
    assert!(result.get("boxes").is_none());

    let bad = server.call(2, "layout", json!({"document": {"source": html, "kind": "html"}, "query": {"select": {"selector": "p::before"}}}));
    assert_eq!(bad.json["ok"], false);
    assert_eq!(bad.json["error"]["code"], "bad_request");
    let missing = server.call(3, "layout", json!({"document": {"source": html, "kind": "html"}, "query": {"select": {}}}));
    assert_eq!(missing.json["error"]["code"], "bad_request");
    server.finish();
}

#[test]
fn errors_have_codes() {
    let mut server = Server::start();
    let bad_xml = server.call(1, "layout", json!({"document": {"source": "<a>", "kind": "xml"}, "query": {"dump": true}}));
    assert_eq!(bad_xml.json["error"]["code"], json!("parse_error"));
    let bad_params = server.call(2, "render", json!({"document": {"kind": "html"}}));
    assert_eq!(bad_params.json["error"]["code"], json!("bad_request"));
    let bad_option = server.call(
        3,
        "render",
        json!({"document": {"source": "<p>x</p>", "kind": "html"}, "options": {"pdfa": "2a", "no_tags": true}}),
    );
    assert_eq!(bad_option.json["error"]["code"], json!("bad_request"));
    for options in [json!({"pdfx": "3"}), json!({"pdfx": "4", "pdfa": "2b"}), json!({"pdfx": "4", "pdfua": "2"}), json!({"pdfx": "4", "pdf_version": "1.7"})] {
        let request = json!({"document": {"source": "<p>x</p>", "kind": "html"}, "options": options});
        assert_eq!(server.call(3, "render", request).json["error"]["code"], json!("bad_request"), "{options}");
    }
    // a failed request changes nothing for the next one
    let (_, doc) = document("loremipsum.html");
    assert!(server.call(4, "render", json!({"document": doc})).json["ok"].as_bool().unwrap());
    server.finish();
}

#[test]
fn not_json_is_a_bad_request_with_a_null_id() {
    let mut server = Server::start();
    server.send_raw(&frame(&json!("x")).iter().map(|b| *b).collect::<Vec<_>>());
    let response = server.receive().unwrap().json;
    assert_eq!(response["error"]["code"], json!("bad_request"));
    assert_eq!(response["id"], Value::Null);
    server.send_raw(b"Content-Length: 5\r\n\r\n{nope");
    let response = server.receive().unwrap().json;
    assert_eq!(response["error"]["code"], json!("bad_request"));
    // still in sync
    assert_eq!(server.call(1, "hello", json!({}))["ok"].clone(), json!(true));
    assert_eq!(server.finish(), 0);
}

impl std::ops::Index<&str> for Response {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        &self.json[key]
    }
}

#[test]
fn a_truncated_frame_exits_with_65() {
    let mut server = Server::start();
    server.send_raw(b"Content-Length: 100\r\n\r\n{\"id\":1");
    assert_eq!(server.finish(), 65);
    let mut server = Server::start();
    server.send_raw(b"Content-Length: nope\r\n\r\n");
    assert_eq!(server.finish(), 65);
}

#[test]
fn a_frame_over_the_limit_is_skipped() {
    let mut command = Command::cargo_bin("umbruch").unwrap();
    command.args(["--serve", "--no-system-fonts"]);
    let mut server = Server::spawn(command);
    // 70 MiB of body
    let body = vec![b' '; 70 << 20];
    server.send_raw(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
    let writer = server.child.stdin.take().unwrap();
    let thread = std::thread::spawn(move || {
        let mut writer = writer;
        writer.write_all(&body).unwrap();
        writer
    });
    let response = server.receive().unwrap().json;
    assert_eq!(response["error"]["code"], json!("too_large"));
    server.child.stdin = Some(thread.join().unwrap());
    assert_eq!(server.call(1, "hello", json!({})).json["ok"], json!(true));
    server.finish();
}

#[test]
fn warnings_come_back_with_the_request() {
    let mut server = Server::start();
    let doc = json!({"source": "<html><body><p>x</p></body></html>", "kind": "html"});
    let first = server.call(1, "render", json!({"document": doc}));
    let warnings = first.json["result"]["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("lang")), "{warnings:?}");
    let with_lang = json!({"source": "<html lang='en'><head><title>t</title></head><body><p>x</p></body></html>", "kind": "html"});
    let second = server.call(2, "render", json!({"document": with_lang}));
    assert_eq!(second.json["result"]["warnings"], json!([]), "a request sees only its own warnings");
    server.finish();
}

#[test]
fn results_do_not_depend_on_earlier_requests() {
    let docs: Vec<Value> = ["loremipsum.html", "flexbox.html", "book.html"].iter().map(|n| document(n).1).collect();
    let fresh: Vec<Vec<u8>> = docs
        .iter()
        .map(|doc| {
            let mut server = Server::start();
            let pdf = server.call(1, "render", json!({"document": doc})).attachment;
            server.finish();
            pdf
        })
        .collect();
    let mut server = Server::start();
    for round in 0..3 {
        for (i, doc) in docs.iter().enumerate().rev() {
            // an error in between
            server.call(0, "render", json!({"document": {"source": "<a>", "kind": "xml"}}));
            let pdf = server.call(1, "render", json!({"document": doc})).attachment;
            assert!(pdf == fresh[i], "round {round}, document {i} differs from a fresh process");
        }
    }
    server.finish();
}

#[test]
fn the_cli_reads_stdin_and_writes_stdout() {
    let (path, _) = document("loremipsum.html");
    let source = std::fs::read(&path).unwrap();
    let mut cmd = common::umbruch().unwrap();
    cmd.args(["--html", "-", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(&source).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stdout.starts_with(b"%PDF-"));
}

#[test]
fn the_engine_renders_the_same_bytes_as_the_cli() {
    use umbruch::{Document, DocumentKind, Engine, EngineConfig, RenderOptions};
    let config = EngineConfig { system_fonts: false, ..Default::default() };
    let engine = Engine::new(config.clone()).unwrap();
    let (path, _) = document("loremipsum.html");
    let mut doc = Document::new(std::fs::read_to_string(&path).unwrap(), DocumentKind::Html);
    doc.base_dir = Path::new(&path).parent().map(Into::into);
    // the date is that of this process: of the environment, or the second in which the file was made
    let date = || {
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs().to_string();
        std::env::var("SOURCE_DATE_EPOCH").unwrap_or_else(|_| now())
    };
    let (epoch, rendered) = (0..100)
        .find_map(|_| {
            let before = date();
            let rendered = engine.render(&doc, &RenderOptions::default()).unwrap();
            (date() == before).then_some((before, rendered))
        })
        .expect("a file that is made within a second");
    assert!(rendered.pdf == cli_at(&epoch, &path, &[]));
    assert!(rendered.pages >= 1);
    // the same settings again are fine; other ones are an error
    assert!(Engine::new(config).is_ok());
    let other = EngineConfig { system_fonts: true, ..Default::default() };
    assert!(Engine::new(other).is_err());
}

fn measure(server: &mut Server, id: i64, probes: Value) -> Vec<Value> {
    let response = server.call(id, "measure", json!({"probes": probes}));
    assert_eq!(response.json["ok"], json!(true), "{}", response.json);
    response.json["result"]["metrics"].as_array().unwrap().clone()
}

fn f(value: &Value) -> f64 {
    value.as_f64().unwrap_or_else(|| panic!("not a number: {value}"))
}

const DEJAVU_10: &str = "font-family: DejaVu Sans; font-size: 10px";

#[test]
fn measure_gives_the_line_box_the_advance_and_the_ink() {
    let mut server = Server::start();
    let metrics = measure(
        &mut server,
        1,
        json!([{"text": "0.5", "css": DEJAVU_10}, {"text": "plain label", "css": DEJAVU_10}, {"text": "", "css": DEJAVU_10}]),
    );
    for m in &metrics[..2] {
        // DejaVu Sans: ascender 0.928 em, descender 0.236 em, no line gap; `line-height: normal`
        // rounds them to whole pixels, as browsers do
        assert_eq!(f(&m["ascent"]), 9.0, "{m}");
        assert_eq!(f(&m["descent"]), 2.0, "{m}");
        assert!((f(&m["height"]) - (f(&m["ascent"]) + f(&m["descent"]))).abs() < 1e-4);
    }
    // the ink is inside of the advance and below the baseline only for the descender
    let label = &metrics[1];
    assert!((f(&label["ink"]["bottom"]) - 2.08).abs() < 0.05, "{label}");
    assert!((f(&label["ink"]["top"]) + 7.6).abs() < 0.1, "{label}");
    assert!(f(&label["ink"]["right"]) <= f(&label["width"]));
    assert!((f(&label["width"]) - 51.73).abs() < 0.05, "{label}");
    // "0.5": no descender, only the overshoot of the round digits
    let digits = &metrics[0];
    assert!(f(&digits["ink"]["bottom"]) > 0.0 && f(&digits["ink"]["bottom"]) < 0.2, "{digits}");
    // nothing is painted for nothing
    assert_eq!(metrics[2]["ink"], Value::Null);
    assert_eq!(metrics[2]["width"].as_f64(), Some(0.0));
    server.finish();
}

#[test]
fn measure_scales_with_the_font_size_and_the_weight() {
    let mut server = Server::start();
    let m = measure(
        &mut server,
        1,
        json!([
            {"text": "Ag", "css": "font-family: DejaVu Sans; font-size: 10px"},
            {"text": "Ag", "css": "font-family: DejaVu Sans; font-size: 20px"},
            {"text": "Ag", "css": "font-family: DejaVu Sans; font-size: 10px; font-weight: bold"},
        ]),
    );
    assert!((f(&m[1]["width"]) - 2.0 * f(&m[0]["width"])).abs() < 0.05);
    assert!((f(&m[1]["ink"]["top"]) - 2.0 * f(&m[0]["ink"]["top"])).abs() < 0.05);
    assert!(f(&m[2]["width"]) > f(&m[0]["width"]), "bold is wider");
    server.finish();
}

#[test]
fn measure_does_not_mix_up_probes_in_a_batch() {
    let mut server = Server::start();
    let probes: Vec<Value> = (0..30)
        .map(|i| json!({"text": if i % 2 == 0 { "x" } else { "Ågj" }, "css": format!("font-family: DejaVu Sans; font-size: {}px", 8 + i)}))
        .collect();
    let batch = measure(&mut server, 1, json!(probes));
    // each one alone gives the same numbers as in the batch
    for (i, probe) in probes.iter().enumerate() {
        let alone = measure(&mut Server::start(), 2, json!([probe]));
        for key in ["width", "ascent", "descent"] {
            assert!((f(&batch[i][key]) - f(&alone[0][key])).abs() < 0.01, "probe {i} {key}");
        }
        for key in ["left", "top", "right", "bottom"] {
            assert!((f(&batch[i]["ink"][key]) - f(&alone[0]["ink"][key])).abs() < 0.01, "probe {i} ink {key}");
        }
    }
    server.finish();
}

#[test]
fn measure_failures_are_per_entry() {
    let mut server = Server::start();
    let m = measure(
        &mut server,
        1,
        json!([
            {"text": "ok", "css": DEJAVU_10},
            {"text": "two\nlines", "css": DEJAVU_10},
            {"markup": "<b>", "css": DEJAVU_10},
            {"text": "both", "markup": "<b>x</b>", "css": DEJAVU_10},
            {"css": DEJAVU_10},
            {"markup": "<b>bold</b> and <i>italic</i>", "css": DEJAVU_10},
        ]),
    );
    assert!(m[0]["width"].is_number());
    assert_eq!(m[1]["error"]["code"], json!("bad_request"));
    assert_eq!(m[2]["error"]["code"], json!("parse_error"));
    assert_eq!(m[3]["error"]["code"], json!("bad_request"));
    assert_eq!(m[4]["error"]["code"], json!("bad_request"));
    assert!(m[5]["width"].is_number(), "{}", m[5]);
    server.finish();
}

#[test]
fn measure_includes_the_rules_and_radicals_of_mathml_in_the_ink() {
    let mut server = Server::start();
    let math = |inner: &str| format!("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">{inner}</math>");
    let m = measure(
        &mut server,
        1,
        json!([
            {"markup": math("<mi>x</mi>"), "css": DEJAVU_10},
            {"markup": math("<mfrac><mi>a</mi><mi>b</mi></mfrac>"), "css": DEJAVU_10},
            {"markup": math("<msqrt><mi>x</mi></msqrt>"), "css": DEJAVU_10},
        ]),
    );
    // the fraction is taller than the letter on both sides of the baseline
    assert!(f(&m[1]["ink"]["top"]) < f(&m[0]["ink"]["top"]) - 1.0, "{m:?}");
    assert!(f(&m[1]["ink"]["bottom"]) > f(&m[0]["ink"]["bottom"]) + 1.0, "{m:?}");
    // the radical sign is to the left of the letter and its bar above it
    assert!(f(&m[2]["ink"]["right"]) - f(&m[2]["ink"]["left"]) > f(&m[0]["ink"]["right"]) - f(&m[0]["ink"]["left"]) + 3.0, "{m:?}");
    assert!(f(&m[2]["ink"]["top"]) < f(&m[0]["ink"]["top"]), "{m:?}");
    server.finish();
}

#[test]
fn measure_reports_the_characters_that_no_font_has() {
    let mut server = Server::start();
    let m = measure(&mut server, 1, json!([{"text": "a\u{10FFFD}b", "css": DEJAVU_10}, {"text": "ab", "css": DEJAVU_10}]));
    assert_eq!(m[0]["missing_glyphs"], json!(["U+10FFFD"]));
    assert_eq!(m[1]["missing_glyphs"], json!([]));
    server.finish();
}

#[test]
fn measure_gives_the_same_answer_cached_and_after_other_requests() {
    let mut server = Server::start();
    let probe = json!([{"text": "stable", "css": DEJAVU_10}]);
    let first = measure(&mut server, 1, probe.clone());
    // other work in between
    let (_, doc) = document("loremipsum.html");
    server.call(2, "render", json!({"document": doc}));
    measure(&mut server, 3, json!([{"text": "something else", "css": "font-size: 30px"}]));
    assert_eq!(measure(&mut server, 4, probe), first);
    // and a fresh process agrees
    assert_eq!(measure(&mut Server::start(), 5, json!([{"text": "stable", "css": DEJAVU_10}])), first);
    server.finish();
}

#[test]
fn too_many_probes_are_too_large() {
    let mut server = Server::start();
    let probes: Vec<Value> = (0..10_001).map(|_| json!({"text": "x", "css": ""})).collect();
    let response = server.call(1, "measure", json!({"probes": probes}));
    assert_eq!(response.json["error"]["code"], json!("too_large"));
    server.finish();
}

fn set_stylesheet(server: &mut Server, id: i64, css: &str) -> Response {
    let response = server.call(id, "set_stylesheet", json!({"css": css}));
    assert_eq!(response.json["ok"], json!(true), "{}", response.json);
    response
}

#[test]
fn hello_says_that_it_remembers_a_stylesheet() {
    let mut server = Server::start();
    let hello = server.call(1, "hello", json!({}));
    assert!(hello.json["result"]["capabilities"].as_array().unwrap().contains(&json!("stylesheet")));
    server.finish();
}

#[test]
fn the_stylesheet_applies_to_later_measurements_and_can_be_replaced() {
    let mut server = Server::start();
    let probe = json!([{"text": "stylesheet", "css": ""}]);
    let plain = f(&measure(&mut server, 1, probe.clone())[0]["width"]);

    let reply = set_stylesheet(&mut server, 2, "div { font-family: DejaVu Sans; font-size: 40px }");
    assert_eq!(reply.json["result"]["warnings"], json!([]));
    let big = f(&measure(&mut server, 3, probe.clone())[0]["width"]);
    assert!(big > 2.0 * plain, "{big} vs {plain}");
    // the probe's own declarations win over the remembered sheet
    let own = measure(&mut server, 4, json!([{"text": "stylesheet", "css": "font-size: 10px"}]));
    assert!(f(&own[0]["width"]) < big / 2.0);

    // replaced, not added to
    set_stylesheet(&mut server, 5, "div { font-family: DejaVu Sans; font-size: 20px }");
    let medium = f(&measure(&mut server, 6, probe.clone())[0]["width"]);
    assert!((medium - big / 2.0).abs() < 0.01 * big, "{medium} vs {big}");

    // and removed: back to what a fresh process says (the cache does not keep the old answer)
    set_stylesheet(&mut server, 7, "");
    assert_eq!(f(&measure(&mut server, 8, probe)[0]["width"]), plain);
    server.finish();
}

#[test]
fn the_stylesheet_applies_to_layouts_and_renders_and_the_document_wins_ties() {
    let mut server = Server::start();
    let page = |style: &str| {
        json!({"source": format!("<style>{style}</style><div id=\"a\">x</div>"), "kind": "html"})
    };
    let height = |server: &mut Server, id: i64, doc: Value| {
        let response = server.call(id, "layout", json!({"document": doc, "query": {"ids": ["a"]}}));
        assert_eq!(response.json["ok"], json!(true), "{}", response.json);
        f(&response.json["result"]["boxes"]["a"]["border_box"]["height"])
    };
    let before = height(&mut server, 1, page(""));
    set_stylesheet(&mut server, 2, "#a { height: 123px; background: red }");
    assert_eq!(height(&mut server, 3, page("")), 123.0);
    assert_ne!(before, 123.0);
    // same specificity: the sheet of the document comes later and wins
    assert_eq!(height(&mut server, 4, page("#a { height: 7px }")), 7.0);
    // render sees it too, and a request without the sheet is the same as before it was set
    let with_sheet = server.call(5, "render", json!({"document": page("")})).attachment;
    set_stylesheet(&mut server, 6, "");
    assert_eq!(height(&mut server, 7, page("")), before);
    let without = server.call(8, "render", json!({"document": page("")})).attachment;
    assert!(with_sheet != without);
    server.finish();
}

#[test]
fn a_stylesheet_with_font_face_is_sent_once_for_many_requests() {
    let mut server = Server::start();
    let reply = set_stylesheet(
        &mut server,
        1,
        "@font-face { font-family: 'mine'; src: local('DejaVu Sans') } div { font-family: 'mine', 'DejaVu Sans'; font-size: 10px }",
    );
    assert_eq!(reply.json["result"]["warnings"], json!([]));
    for round in 0..3 {
        let m = measure(&mut server, 10 + round, json!([{"text": "0.5", "css": ""}]));
        assert_eq!(f(&m[0]["ascent"]), 9.0, "{}", m[0]);
    }
    server.finish();
}

#[test]
fn set_stylesheet_reports_parse_warnings_and_bad_requests() {
    let mut server = Server::start();
    let reply = set_stylesheet(&mut server, 1, "div { no-such-property: 1 }");
    assert!(!reply.json["result"]["warnings"].as_array().unwrap().is_empty(), "{}", reply.json);
    for params in [json!({}), json!({"css": 3}), json!({"css": "", "base_dir": 3})] {
        let response = server.call(2, "set_stylesheet", params);
        assert_eq!(response.json["error"]["code"], json!("bad_request"));
    }
    server.finish();
}

#[test]
fn a_probe_cannot_carry_a_stylesheet() {
    let mut server = Server::start();
    let style = "<style>@font-face { font-family: 'zz'; src: local('DejaVu Sans') }</style>";
    let probes = json!([{"markup": style, "css": ""}, {"markup": "<span>a<STYLE>x{}</STYLE></span>", "css": ""}, {"text": "ok", "css": DEJAVU_10}]);
    // (twice: an error is not cached)
    for id in [1, 2] {
        let m = measure(&mut server, id, probes.clone());
        for entry in &m[..2] {
            assert_eq!(entry["error"]["code"], json!("bad_request"), "{entry}");
            assert!(entry["error"]["message"].as_str().unwrap().contains("set_stylesheet"));
        }
        assert!(f(&m[2]["width"]) > 0.0);
    }
    server.finish();
}

#[test]
fn a_stylesheet_applies_to_every_chunk_of_a_large_measure() {
    let mut server = Server::start();
    set_stylesheet(&mut server, 1, "@font-face { font-family: 'zz'; src: local('DejaVu Sans'); font-weight: 700 }");
    let css = "font-family: zz; font-size: 10px; font-weight: 700";
    // the same text before and after the end of the first batch of 200 probes
    let mut probes: Vec<Value> = (0..450).map(|i| json!({"text": format!("hello{}", i % 10), "css": css})).collect();
    let m = measure(&mut server, 2, json!(probes));
    let widths: Vec<f64> = m.iter().map(|m| f(&m["width"])).collect();
    assert!(widths.iter().all(|w| *w > 0.0));
    // and it is the face of the style sheet, not the fallback
    let direct = measure(&mut server, 3, json!([{"text": "hello0", "css": "font-family: DejaVu Sans; font-size: 10px; font-weight: 700"}]));
    assert_eq!(widths[0], f(&direct[0]["width"]));
    assert_eq!(widths[440], f(&direct[0]["width"]));
    // identical texts have identical widths wherever they are in the request
    for (i, p) in probes.iter().enumerate() {
        let first = probes.iter().position(|q| q["text"] == p["text"]).unwrap();
        assert_eq!(widths[i], widths[first], "probe {i}");
    }
    server.finish();
}
