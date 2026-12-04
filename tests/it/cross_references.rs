//! `target-counter()`, `target-counters()` and `target-text()`: the content of a table of
//! contents that reads what is further down in the document, tested through the layout dump.

use crate::common;

use serde_json::Value;

/// The text of every paragraph that the layout drew, in the order of the dump.
fn texts(name: &str, html: &str) -> Vec<String> {
    let (dump, _) = laid_out(name, html);
    texts_of(&dump)
}

fn texts_of(dump: &Value) -> Vec<String> {
    dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .map(|paragraph| {
            paragraph["pieces"].as_array().into_iter().flatten().filter_map(|piece| piece["text"].as_str()).collect()
        })
        .collect()
}

/// The layout dump of a document, and the log of the layout (what the patches of the references
/// did, and how often the document was constructed).
fn laid_out(name: &str, html: &str) -> (Value, String) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("xref_{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "umbruch::layout=info")
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("xref_{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    (serde_json::from_slice(&output.stdout).unwrap(), String::from_utf8_lossy(&output.stderr).into_owned())
}

/// How often the layout constructed the document: once for every layout of it.
fn layouts(log: &str) -> usize {
    log.matches("TIMED: construct").count()
}

/// Whether a paragraph ends with `wanted` (the link text that comes before the content is
/// not of interest).
fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text.ends_with(wanted))
}

#[test]
fn a_table_of_contents_reads_counters_text_and_pages_of_what_follows() {
    let texts = texts(
        "toc",
        r##"<style>
        body { counter-reset: h1 }
        h1 { counter-increment: h1; break-before: page }
        a::after { content: target-counter(attr(href), h1) " " target-text(attr(href)) " " target-counter(attr(href), page) }
        a { display: block }
        </style>
        <nav><a href="#a">.</a><a href="#b">.</a></nav>
        <h1 id="a">Alpha <em>one</em></h1><h1 id="b">Beta</h1>"##,
    );
    assert!(has(&texts, "1 Alpha one 2"), "{texts:?}");
    assert!(has(&texts, "2 Beta 3"), "{texts:?}");
}

#[test]
fn the_page_counter_follows_the_counter_of_the_page_rules() {
    let texts = texts(
        "page_counter",
        r##"<style>
        @page :first { counter-reset: page 10 }
        h1 { break-before: page }
        a::after { content: target-counter(attr(href), page, lower-roman) }
        </style>
        <a href="#a">.</a><h1 id="a">Alpha</h1>"##,
    );
    // the first page is 11, so the chapter on the second page is 12
    assert!(has(&texts, "xii"), "{texts:?}");
}

#[test]
fn a_table_of_contents_that_grows_moves_what_it_points_at() {
    // 60 entries fill more than one page, so the chapter is on page 3, not page 2 as the first
    // layout (with no numbers yet, and so shorter entries) finds
    let links: String = (0..60).map(|_| r##"<a href="#a">.</a>"##).collect();
    let texts = texts(
        "settles",
        &format!(
            r##"<style>
            a {{ display: block; margin: 8px 0 }}
            a::after {{ content: "page " target-counter(attr(href), page) }}
            h1 {{ break-before: page }}
            </style>{links}<h1 id="a">Alpha</h1>"##
        ),
    );
    let numbers: Vec<_> = texts.iter().filter(|text| text.contains("page ")).collect();
    assert_eq!(numbers.len(), 60);
    assert!(numbers.iter().all(|text| **text == *numbers[0]), "{numbers:?}");
    assert!(!numbers[0].ends_with("page 2"), "the list is longer than one page");
}

#[test]
fn nested_counters_are_joined_and_a_missing_target_is_empty() {
    let texts = texts(
        "nested",
        r##"<style>
        ol { counter-reset: n } li { counter-increment: n; display: block } a { display: block }
        a::after { content: "[" target-counters(attr(href), n, ".") "]" }
        .gone::after { content: "{" target-counter(attr(href), n) "}" }
        </style>
        <a href="#x">.</a><a class="gone" href="#nope">.</a>
        <ol><li><ol><li>a</li><li id="x">b</li></ol></li></ol>"##,
    );
    assert!(has(&texts, "[1.2]"), "{texts:?}");
    assert!(has(&texts, "{}"), "{texts:?}");
}

#[test]
fn a_table_of_contents_is_tagged_as_one() {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join("xref_tagged.html");
    let output = dir.join("xref_tagged.pdf");
    std::fs::write(
        &input,
        r##"<style>ol { list-style: none } a::after { content: leader('.') target-counter(attr(href), page) }
        h1 { break-before: page }</style>
        <nav role="doc-toc"><ol><li><a href="#a">One</a><ol><li><a href="#b">Sub</a></li></ol></li></ol></nav>
        <h1 id="a">One</h1><h2 id="b">Sub</h2>"##,
    )
    .unwrap();
    let status = common::umbruch().unwrap().arg("--no-compression").arg(&input).arg(&output).status().unwrap();
    assert!(status.success());
    let pdf = String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned();
    // a table of contents, two nested ones (the table and the list of the sub-entries), and
    // an item for each entry that holds a reference to the link
    let items = pdf.matches("/S /TOCI").count();
    // ("/S /TOC" is also the start of "/S /TOCI")
    assert_eq!((pdf.matches("/S /TOC").count() - items, items), (2, 2));
    assert_eq!(pdf.matches("/S /Reference").count(), 2);
}

/// Where the text and the lines of a dump are, which a patch of the texts of references moves.
fn placed(dump: &Value) -> Value {
    serde_json::json!({
        "text": dump["paint"]["text"].as_array().unwrap().iter().map(|text| {
            serde_json::json!([text["page"], text["x"], text["y"], texts_of(&serde_json::json!({"paint": {"text": [text]}}))])
        }).collect::<Vec<_>>(),
        "lines": dump["paint"]["lines"],
        "rects": dump["paint"]["rects"],
    })
}

#[test]
fn the_numbers_of_a_table_of_contents_are_patched_in_without_a_second_layout() {
    for align in ["left", "right", "center", "justify"] {
        for leader in ["", "leader('.')"] {
            let style = format!("h1 {{ break-before: page }} a {{ display: block; text-align: {align} }}");
            let (patched, log) = laid_out(
                "patched",
                &format!(
                    r##"<style>{style} a::after {{ content: {leader} target-counter(attr(href), page) }}</style>
                    <a href="#a">See</a><a href="#b">Also</a><h1 id="a">A</h1><h1 id="b">B</h1>"##
                ),
            );
            assert!(log.contains("(Done)"), "{align} {leader}: {log}");
            assert_eq!(layouts(&log), 1, "{align} {leader}");
            // as if the numbers had been there from the start
            let (written, _) = laid_out(
                "written",
                &format!(
                    r##"<style>{style} .x::after {{ content: {leader} "2" }} .y::after {{ content: {leader} "3" }}</style>
                    <a class="x" href="#z">See</a><a class="y" href="#z">Also</a><h1>A</h1><h1>B</h1>"##
                ),
            );
            assert_eq!(placed(&patched), placed(&written), "{align} {leader}");
        }
    }
}

#[test]
fn a_reference_that_changes_the_lines_of_its_paragraph_is_laid_out_again() {
    // ("See page 10." fits on a line, the real number does not)
    let (dump, log) = laid_out(
        "relaid",
        r##"<style>@page :first { counter-reset: page 99990 } h1 { break-before: page } p { width: 110px }
        a::after { content: target-counter(attr(href), page) }</style>
        <p>See page <a href="#a"></a>.</p><h1 id="a">Alpha</h1>"##,
    );
    assert!(log.contains("(Broken)"), "{log}");
    assert_eq!(layouts(&log), 2);
    assert!(has(&texts_of(&dump), "99992."), "{:?}", texts_of(&dump));
}

#[test]
fn a_reference_whose_text_is_transformed_is_laid_out_again() {
    let (dump, log) = laid_out(
        "transformed",
        r##"<style>h1 { break-before: page } a { display: block; text-transform: uppercase }
        a::after { content: target-counter(attr(href), page, lower-roman) }</style>
        <a href="#a">p. </a><h1 id="a">Alpha</h1>"##,
    );
    assert!(log.contains("(Unpatchable)"), "{log}");
    assert_eq!(layouts(&log), 2);
    assert!(has(&texts_of(&dump), "II"), "{:?}", texts_of(&dump));
}
