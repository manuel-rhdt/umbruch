//! Counters of the document in the margin boxes (CSS Paged Media 3, "Page-based counters"): a
//! counter that the page context does not set has the value that it has "as if the page-margin
//! box were an element within the document at the start of the page, inside the deepest element
//! in the normal flow that spans the page break".

use super::common;
use serde_json::Value;
use std::path::Path;

fn render(input: &Path, name: &str) -> Value {
    let dir = common::tmp_dir(module_path!());
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(input)
        .arg(dir.join(format!("{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn dump(name: &str, html: &str) -> Value {
    let dir = common::tmp_dir(module_path!());
    std::fs::create_dir_all(dir).unwrap();
    let input = dir.join(format!("{name}.html"));
    std::fs::write(&input, html).unwrap();
    render(&input, name)
}

/// The texts of the margin boxes of every page, in the order in which they are drawn.
fn margin_texts(dump: &Value) -> Vec<Vec<String>> {
    let runs = dump["paint"]["text"].as_array().unwrap();
    let pages = runs.iter().map(|run| run["page"].as_u64().unwrap() + 1).max().unwrap();
    (0..pages)
        .map(|page| {
            runs.iter()
                .filter(|run| run["page"] == page && run["ops"][0]["op"] == "artifact")
                .map(|run| {
                    run["pieces"].as_array().unwrap().iter().map(|piece| piece["text"].as_str().unwrap()).collect()
                })
                .collect()
        })
        .collect()
}

/// `count` lines of text, each `20pt` high with the style of [`chapters`].
fn lines(count: usize) -> String {
    vec!["x"; count].join("<br>")
}

#[test]
fn a_margin_box_reads_the_counters_at_the_start_of_the_page() {
    // ten lines make a page. The first section is on pages 1 and 2, the second (which starts a
    // page) on pages 3 and 4, where `b` comes after the break.
    let html = format!(
        "<style>@page {{ size: 300pt 300pt; margin: 50pt 40pt; \
           @top-left {{ content: counter(chapter) '/' counters(sec, '.') }} }} \
         body {{ counter-reset: chapter; margin: 0; font-size: 10pt; line-height: 20pt }} \
         section {{ counter-increment: chapter; counter-reset: sec; break-before: page }} \
         h2 {{ counter-increment: sec; margin: 0; font-size: 10pt }} p {{ margin: 0 }}</style>\
         <section><h2>a</h2><p>{}</p></section><section><p>{}</p><h2>b</h2><p>y</p></section>",
        lines(15),
        lines(12),
    );
    assert_eq!(
        margin_texts(&dump("chapters", &html)),
        [
            // the start of the document: `chapter` and `sec` are not in scope yet
            ["0/0"],
            // inside the paragraph of `a`
            ["1/1"],
            // between the sections: the second section has not counted yet, and `sec` of the
            // first one is in scope for it
            ["1/1"],
            // inside the paragraph of the second section, before `b`
            ["2/0"],
        ]
    );
}

#[test]
fn counters_in_a_margin_box_joins_the_nested_counters() {
    // the second page starts inside the paragraph of the inner box, after its two `h` and the
    // one of the outer box
    let html = format!(
        "<style>@page {{ size: 300pt 300pt; margin: 50pt 40pt; \
           @top-left {{ content: counters(s, '.', upper-roman) ' ' counter(s) }} }} \
         body {{ margin: 0; font-size: 10pt; line-height: 20pt }} div {{ counter-reset: s }} \
         h3 {{ counter-increment: s; margin: 0; font-size: 10pt }} p {{ margin: 0 }}</style>\
         <div><h3>a</h3><div><h3>b</h3><h3>c</h3><p>{}</p></div></div>",
        lines(12),
    );
    assert_eq!(margin_texts(&dump("nested", &html)), [["0 0"], ["I.II 2"]]);
}

#[test]
fn wpt_page_counters_000() {
    // css/css-page/page-counters-000.xht asks for “Chapter 0” on the first page and
    // “Chapter 4” on the second. The second page starts with the fourth chapter, whose break
    // comes before it: the deepest element that spans the break is the body, and the margin box
    // is before the fourth chapter, which has not counted yet (the test, from 2003, is older than
    // that text of the specification).
    let input = common::wpt_root().join("css/css-page/page-counters-000.xht");
    assert_eq!(margin_texts(&render(&input, "page_counters_000")), [["Chapter 0"], ["Chapter 3"]]);
}
