//! Forced line breaks (`<br>` and preserved new lines): white space in front of them hangs, and a
//! break at the end of a block does not start a line of its own.

use crate::common;

fn check_layout(name: &str, html: &str) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("forced_line_breaks__{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg(format!("--font-dir={}", common::wpt_fonts().display()))
        .arg("--check-layout")
        .arg(&input)
        .arg(dir.join(format!("forced_line_breaks__{name}.pdf")))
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
fn spaces_in_front_of_a_break_do_not_make_an_empty_line() {
    // Ahem: every character is 20 pixels wide, so `aaa` fills the 60 pixels of the line (as a
    // markdown line with two trailing spaces does, which is `aaa  <br>`)
    check_layout(
        "trailing_spaces",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 20px/24px Ahem } div { width: 60px }</style>
<div data-expected-height="48">aaa <br>c</div>
<div data-expected-height="48">aaa  <br>c</div>
<div data-expected-height="48">aaa<span> </span><br>c</div>
<div data-expected-height="48" style="white-space: pre-line">aaa <br>c</div>
<div data-expected-height="48" style="white-space: pre-line">aaa<span> </span><span>
</span>c</div>
<div data-expected-height="72">aaa  <br>bb  <br>c</div>"#,
    );
}

#[test]
fn a_break_at_the_end_of_a_block_ends_the_last_line() {
    check_layout(
        "at_the_end",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 20px/24px Ahem } div { width: 200px }</style>
<div data-expected-height="24">x<br></div>
<div data-expected-height="24">x<br> </div>
<div data-expected-height="24"><span>x<br></span></div>
<div data-expected-height="24" style="white-space: pre">x
</div>
<div data-expected-height="24" style="white-space: pre-line">x
</div>
<div data-expected-height="24" style="white-space: pre-wrap">x
</div>
<div data-expected-height="48">x<br><br></div>
<div data-expected-height="48" style="white-space: pre">x

</div>
<div data-expected-height="24"><br></div>
<div data-expected-height="48"><br>x</div>"#,
    );
}

#[test]
fn a_space_at_the_end_of_nowrap_text_breaks_where_the_parent_wraps() {
    // the break after the space of a `nowrap` span belongs to the element around the spans
    check_layout(
        "nowrap_spans",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; font: 20px/1 Ahem }
  div { width: 100px }
  .n { white-space: nowrap }
</style>
<div data-expected-height="40"><span class="n">X </span> <span class="n">X </span> <span class="n">X </span> <span class="n">X </span> <span class="n">X </span> <span class="n">X </span></div>
<div data-expected-height="40" style="width: 0"><span class="n">AA </span> BB</div>
<div data-expected-height="40" style="width: 0"><span class="n">AA </span>BB</div>
<div data-expected-height="20" style="width: 0"><span class="n">AA <b>BB</b> CC</span></div>
<div data-expected-height="20"><span class="n">X </span></div>"#,
    );
}

#[test]
fn a_br_ends_the_line_where_white_space_is_preserved() {
    // (the boxes are wide enough for the words to share a line without the `<br>`)
    check_layout(
        "br_in_preserved_white_space",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 20px/24px Ahem } div { width: 200px }</style>
<div data-expected-height="48" style="white-space: pre">aa<br>b</div>
<div data-expected-height="72" style="white-space: pre">aa<br>b<br>c</div>
<div data-expected-height="48" style="white-space: pre-wrap">aa<br>b</div>
<div data-expected-height="48" style="white-space: pre-line">aa<br>b</div>
<div data-expected-height="48" style="white-space: pre"><span>aa</span><br><span>b</span></div>"#,
    );
}

#[test]
fn a_br_alone_between_blocks_has_a_line() {
    // the `<br>` is in an anonymous block of its own, with one line (two `<br>`s, two lines);
    // an empty inline box between the blocks has no line
    check_layout(
        "br_between_blocks",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 16px/20px Ahem }</style>
<div data-expected-height="60"><div>x</div><br><div>x</div></div>
<div data-expected-height="80"><div>x</div><br><br><div>x</div></div>
<div data-expected-height="40"><br><div>x</div></div>
<div data-expected-height="40"><div>x</div><br></div>
<div data-expected-height="60"><div>x</div><span><br></span><div>x</div></div>
<div data-expected-height="40"><div>x</div><span></span><div>x</div></div>"#,
    );
}

#[test]
fn an_empty_inline_box_behind_a_br_at_the_end_has_no_line() {
    // (a box that has text behind it, or a padding or margin, or that is not empty, has a line)
    check_layout(
        "empty_box_behind_br",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 16px/20px Ahem }</style>
<div data-expected-height="20">a<br><i></i></div>
<div data-expected-height="20">a<br> <a id="q"></a></div>
<div data-expected-height="20">a<br><b><i></i></b><u dir="rtl"></u></div>
<div data-expected-height="20"><br><i></i></div>
<div data-expected-height="20">a<br><i style="font-size: 50px; line-height: 70px"></i></div>
<div data-expected-height="20"><span style="white-space: pre">a
</span><i></i></div>
<div data-expected-height="60"><div>x</div><br><i></i><div>x</div></div>
<div data-expected-height="40">a<br><i></i><br><i></i></div>
<div data-expected-height="40">a<br><i></i>b</div>
<div data-expected-height="40">a<br><i style="padding: 1px"></i></div>
<div data-expected-height="40">a<br><i style="margin-left: 1px"></i></div>
<div data-expected-height="40">a<br><i style="white-space: pre"> </i></div>
<div data-expected-height="40">a<br><i>&nbsp;</i></div>
<div data-expected-height="40">a<br><i style="display: inline-block"></i></div>
<div data-expected-height="40">a<br><math><mspace width="1px"/></math></div>"#,
    );
}
