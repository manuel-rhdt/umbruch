//! `overflow-wrap` (and its alias `word-wrap`): a word that is too wide for its line is broken
//! at the end of the line, if nothing else can be.

use crate::common;

fn check_layout(name: &str, html: &str) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("overflow_wrap__{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg(format!("--font-dir={}", common::wpt_fonts().display()))
        .arg("--check-layout")
        .arg(&input)
        .arg(dir.join(format!("overflow_wrap__{name}.pdf")))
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
    .b { overflow-wrap: break-word } .a { overflow-wrap: anywhere } .w { word-wrap: break-word }\
    </style>";

#[test]
fn a_long_word_is_broken_only_with_overflow_wrap() {
    check_layout(
        "long_word",
        &format!(
            r#"{STYLE}
<div data-expected-height="20">XXXXXXXXXXXX</div>
<div class="b" data-expected-height="60">XXXXXXXXXXXX</div>
<div class="a" data-expected-height="60">XXXXXXXXXXXX</div>
<div class="w" data-expected-height="60">XXXXXXXXXXXX</div>"#
        ),
    );
}

#[test]
fn a_word_moves_to_a_line_before_it_is_broken() {
    // `XX ` stays alone on its line: the long word starts on the next one
    check_layout(
        "own_line",
        &format!(
            r#"{STYLE}
<div class="b" data-expected-height="80">XX XXXXXXXXXXXX</div>
<div class="b" data-expected-height="40">XXXX XXXXX</div>
<div class="b" style="text-align: justify" data-expected-height="120">XX XXXXXXXXXXXXXXXXXXX XX XX</div>"#
        ),
    );
}

#[test]
fn a_word_is_broken_across_inline_boxes_and_in_preserved_white_space() {
    check_layout(
        "inline_and_pre",
        &format!(
            r#"{STYLE}
<div class="b" data-expected-height="60"><span>XXXXXXX</span><span>XXXXXXX</span></div>
<div class="b" style="white-space: pre-wrap" data-expected-height="120">XXXXXXXXXXXX
XXXXXXXXXXXXXXX</div>
<div class="b" style="white-space: nowrap" data-expected-height="20">XXXXXXXXXXXX</div>"#
        ),
    );
}

#[test]
fn only_anywhere_counts_for_the_min_content_width() {
    check_layout(
        "min_content",
        &format!(
            r#"{STYLE}
<div class="b" style="width: min-content" data-expected-width="240" data-expected-height="20">XXXXXXXXXXXX</div>
<div class="a" style="width: min-content" data-expected-width="20" data-expected-height="240">XXXXXXXXXXXX</div>"#
        ),
    );
}
