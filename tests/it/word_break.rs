//! `word-break`: where a line may break between letters.

use crate::common;

fn check_layout(name: &str, html: &str) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("word_break__{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg(format!("--font-dir={}", common::wpt_fonts().display()))
        .arg("--check-layout")
        .arg(&input)
        .arg(dir.join(format!("word_break__{name}.pdf")))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

// Ahem: every character is 20 pixels wide and high, so a line of 100 pixels holds five.
const STYLE: &str = "<!DOCTYPE html><style>\
    body { margin: 0; font: 20px/20px Ahem } div { width: 100px }\
    .all { word-break: break-all } .keep { word-break: keep-all } .word { word-break: break-word }\
    </style>";

#[test]
fn break_all_breaks_a_word_where_the_line_is_full() {
    check_layout(
        "break_all",
        &format!(
            r#"{STYLE}
<div data-expected-height="20">XXXXXXXXXXXX</div>
<div class="all" data-expected-height="60">XXXXXXXXXXXX</div>
<div class="all" data-expected-height="40">XX XXXXXXX</div>
<div class="all" data-expected-height="40" data-expected-width="100">XXX<span>XXXXXXX</span></div>"#
        ),
    );
}

#[test]
fn break_all_counts_for_the_min_content_width() {
    check_layout(
        "break_all_min_content",
        &format!(
            r#"{STYLE}
<div class="all" style="width: min-content" data-expected-width="20" data-expected-height="80">XXXX</div>
<div style="width: min-content" data-expected-width="80" data-expected-height="20">XXXX</div>"#
        ),
    );
}

#[test]
fn break_all_applies_to_the_inline_boxes_that_have_it() {
    // the break between the two texts is one of the span
    check_layout(
        "break_all_inline",
        &format!(
            r#"{STYLE}
<div data-expected-height="20">XXXX<span>XXXXXXXXX</span>XXX</div>
<div data-expected-height="80">XXXXXXXXXX<span class="all">XXXXXXXXX</span>XXX</div>"#
        ),
    );
}

#[test]
fn break_all_works_where_white_space_is_preserved() {
    check_layout(
        "break_all_pre_wrap",
        &format!(
            r#"{STYLE}
<div class="all" style="white-space: pre-wrap" data-expected-height="60">XXXXXXXXXXXX</div>
<div class="all" style="white-space: pre-wrap" data-expected-height="80">XXXXXXXXXXXX
XX</div>"#
        ),
    );
}

#[test]
fn keep_all_keeps_the_breaks_after_hyphens() {
    check_layout(
        "keep_all",
        &format!(
            r#"{STYLE}
<div class="keep" style="width: 60px" data-expected-height="60">AB-CD-EF</div>
<div class="keep" style="width: 60px" data-expected-height="40">AB CDEF</div>"#
        ),
    );
}

#[test]
fn break_word_is_overflow_wrap_anywhere() {
    // (unlike `break-all`, the long word moves to a line of its own first)
    check_layout(
        "break_word",
        &format!(
            r#"{STYLE}
<div class="word" data-expected-height="60">XXXXXXXXXXXX</div>
<div class="word" style="overflow-wrap: normal" data-expected-height="60">XXXXXXXXXXXX</div>
<div class="word" style="width: min-content" data-expected-width="20">XXXX</div>
<div class="word" data-expected-height="60">XX XXXXXXX</div>"#
        ),
    );
}
