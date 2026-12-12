//! `line-height: normal` is the ascent, the descent and the line gap of the font, each rounded to
//! whole pixels as browsers do (not a multiple of the font size).

use crate::common;

fn check_layout(name: &str, html: &str) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("line_height_normal__{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg(format!("--font-dir={}", common::wpt_fonts().display()))
        .arg("--check-layout")
        .arg(&input)
        .arg(dir.join(format!("line_height_normal__{name}.pdf")))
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
fn normal_line_height_follows_the_metrics_of_the_font() {
    // Ahem: ascent 0.8 em, descent 0.2 em, no line gap. DejaVu Sans: 0.928 em and 0.236 em, no gap:
    // 16px is 14.85 + 3.78 rounded to 15 + 4, and 20px is 18.56 + 4.72 rounded to 19 + 5.
    check_layout(
        "normal",
        r#"<!DOCTYPE html>
<style>body { margin: 0 }</style>
<div style="font: 20px Ahem" data-expected-height="20">x</div>
<div style="font: 10px Ahem" data-expected-height="20">x<br>x</div>
<div style="font: 16px DejaVu Sans" data-expected-height="19">x</div>
<div style="font: 20px DejaVu Sans" data-expected-height="24">x</div>
<div style="font: 20px/1.5 Ahem" data-expected-height="30">x</div>"#,
    );
}
