//! A line whose font size is zero has no height, and must not crash the layout. `font-size: 0`
//! is used for spacers and to take the white space between inline boxes out of a line. A line with
//! nothing but empty inline boxes is not there at all.

use crate::common;

fn check_layout(name: &str, html: &str) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("zero_height_lines__{}.html", name));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    let output = common::umbruch()
        .unwrap()
        .args(["--check-layout"])
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("zero_height_lines__{}.pdf", name)))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_paragraph_with_a_font_size_of_zero_has_no_height() {
    check_layout(
        "paragraph",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; font-family: sans-serif; font-size: 16px; }
  p { margin: 0; padding: 0; border: 0; }
</style>
<p data-expected-height="0" style="font-size: 0pt; line-height: 1.2">&nbsp;</p>
<p data-expected-height="20" style="line-height: 20px">text</p>
"#,
    );
}

/// The inline box of the span has no height either, so it does not make the line any higher
/// (with the `line-height` of 20px of the div it would: its box would be 20px high, centered on
/// its own baseline).
#[test]
fn an_inline_with_no_height_does_not_change_the_line() {
    check_layout(
        "inline",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; font-family: sans-serif; font-size: 16px; }
  div { line-height: 20px; }
</style>
<div data-expected-height="20">before <span style="font-size: 0; line-height: 0">hidden</span> after</div>
"#,
    );
}

/// CSS 2.1, 9.4.2. The heights are the ones of Chromium.
#[test]
fn empty_inline_boxes_have_no_line() {
    let boxes = |height: u32, contents: &[&str]| -> String {
        contents.iter().map(|content| format!("<div data-expected-height={height}>{content}</div>\n")).collect()
    };
    let html = [
        "<!DOCTYPE html><style>body { margin: 0; font: 10px/20px sans-serif } .before::before { content: '' }</style>",
        &boxes(
            0,
            &[
                "<span></span>",
                " <span> </span> <b><i></i></b> <!-- --> ",
                "<a id=x></a>",
                "<div class=before></div>",
                "<bdi></bdi><span dir=rtl></span>",
                // (what does not take room at the ends of the box)
                "<span style='padding: 3px 0; border-top: 1px solid; margin: 5px 0; font-size: 40px; line-height: 50px; vertical-align: 10px'></span>",
                "<span></span><b style='position: absolute'>a</b>",
                "<span><b style='float: left; height: 0'>a</b></span>",
                "<div style='white-space: pre'><span></span></div>",
                "<div style='display: flex'><p style='margin: 0'><span></span></p></div>",
                "<div style='columns: 2'><span></span></div>",
                "<table cellspacing=0 cellpadding=0><tr><td><span></span><td><b></b></table>",
            ],
        ),
        &boxes(
            20,
            &[
                "<span></span><br>",
                "a<br><span></span>",
                "<div>a</div><span></span>",
                "<span style='padding-left: 1px'></span>",
                "<span style='margin: 0 -3px 0 3px'></span>",
                "<span></span>&nbsp;",
                "&shy;",
                "<span style='display: inline-block'></span>",
                "<img width=0 height=0>",
                "<svg width=0 height=0></svg>",
                "<div style='white-space: pre'><span> </span></div>",
                // (the last line of the box is the one of the text)
                "a<span style='display: inline-block'><div>b</div><div><span></span></div></span>",
                "<ul style='margin: 0'><li><span></span></ul>",
            ],
        ),
        &boxes(6, &["<div style='padding: 3px'><span></span></div>"]),
        &boxes(7, &["<div style='min-height: 7px'><span></span></div>"]),
    ];
    check_layout("empty_boxes", &html.concat());
}

#[test]
fn empty_inline_boxes_have_no_line_in_vertical_text() {
    let column = |width: u32, content: &str| format!("<div data-expected-width={width}>{content}</div>");
    let html = [
        "<!DOCTYPE html><style>body { margin: 0; font: 10px/20px sans-serif } div { writing-mode: vertical-rl; float: left }</style>",
        &column(0, "<span></span>"),
        &column(0, "<span style='padding: 0 3px'></span>"),
        &column(20, "<span style='padding: 3px 0'></span>"),
        &column(20, "<span style='margin-top: 3px'></span>"),
        &column(20, "<span style='border-bottom: 1px solid'><b></b></span>"),
        &column(20, "a"),
    ];
    check_layout("empty_vertical_boxes", &html.concat());
}

#[test]
fn margins_collapse_through_a_block_with_empty_inline_boxes() {
    let content = |inner: &str| {
        format!(
            "<!DOCTYPE html><style>body {{ margin: 0; font: 10px/20px sans-serif }} p {{ margin: 10px 0 }}</style>
             <div style='overflow: hidden; position: relative'><p>a</p><p>{inner}</p><p data-offset-y=40>b</p></div>"
        )
    };
    for (name, inner) in [("nothing", ""), ("target", "<a id=x></a>"), ("spaces", " <span> <b></b> </span> ")] {
        check_layout(&format!("collapsing_{name}"), &content(inner));
    }
}

#[test]
fn empty_inline_boxes_do_not_make_a_page() {
    let css = "@page { size: 60px 60px; margin: 10px } p, div { margin: 0; font: 10px/20px sans-serif }";
    let pages = |body: &str| {
        let document = crate::fixed_boxes::document(css, body);
        let pages = crate::fixed_boxes::engine().layout(&document, &Default::default()).unwrap().into_print_pages();
        pages.pages.len()
    };
    let full = "<p>a</p><p>b</p>";
    assert_eq!(pages(full), 1);
    assert_eq!(pages(&format!("{full}<div><span></span></div>")), 1);
    assert_eq!(pages(&format!("{full}<div><span></span></div><p>c</p>")), 2);
    assert_eq!(pages("<span></span>"), 1);
}
