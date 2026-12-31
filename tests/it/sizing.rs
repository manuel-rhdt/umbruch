//! `box-sizing`, `min-width`, `max-width`, `min-height` and `max-height`.
//! `data-expected-width` and `data-expected-height` are border box sizes.

use crate::common;

use std::process::Output;

fn run(name: &str, html: &str) -> Output {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("sizing__{}.html", name));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    common::umbruch()
        .unwrap()
        .args(["--check-layout"])
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("sizing__{}.pdf", name)))
        .output()
        .unwrap()
}

fn check_layout(name: &str, html: &str) {
    let output = run(name, html);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn box_sizing_content_box_is_the_default() {
    check_layout(
        "content_box_default",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  div { width: 100px; height: 20px; padding: 10px; border: 5px solid black; }
</style>
<div data-expected-width="130" data-expected-height="50"></div>
"#,
    );
}

#[test]
fn box_sizing_border_box_includes_padding_and_border() {
    check_layout(
        "border_box",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  div { box-sizing: border-box; width: 100px; height: 50px; padding: 10px; border: 5px solid black; }
</style>
<div data-expected-width="100" data-expected-height="50"></div>
"#,
    );
}

#[test]
fn box_sizing_explicit_content_box_and_keyword_reset() {
    check_layout(
        "content_box_explicit",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  div { box-sizing: border-box; width: 100px; height: 20px; padding: 10px; }
  #a { box-sizing: content-box; }
  #b { box-sizing: initial; }
</style>
<div id="a" data-expected-width="120" data-expected-height="40"></div>
<div id="b" data-expected-width="120" data-expected-height="40"></div>
"#,
    );
}

#[test]
fn box_sizing_is_not_inherited() {
    check_layout(
        "box_sizing_not_inherited",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  #outer { box-sizing: border-box; width: 200px; height: 20px; }
  #inner { width: 100px; height: 10px; padding: 10px; }
</style>
<div id="outer"><div id="inner" data-expected-width="120" data-expected-height="30"></div></div>
"#,
    );
}

#[test]
fn min_and_max_width() {
    check_layout(
        "min_max_width",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  div { height: 10px; }
  #minw { width: 50px; min-width: 120px; }
  #maxw { width: 300px; max-width: 150px; }
  #auto_max { max-width: 250px; }
  #auto_min { width: auto; min-width: 500px; }
  #pct_max { width: 50%; max-width: 120px; }
  #pct_min { width: 10%; min-width: 25%; }
  #min_wins { width: 10px; min-width: 100px; max-width: 50px; }
  #none { width: 300px; max-width: none; }
</style>
<div id="minw" data-expected-width="120"></div>
<div id="maxw" data-expected-width="150"></div>
<div id="auto_max" data-expected-width="250"></div>
<div id="auto_min" data-expected-width="500"></div>
<div id="pct_max" data-expected-width="120"></div>
<div id="pct_min" data-expected-width="100"></div>
<div id="min_wins" data-expected-width="100"></div>
<div id="none" data-expected-width="300"></div>
"#,
    );
}

#[test]
fn min_and_max_height() {
    check_layout(
        "min_max_height",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  #minh { height: 10px; min-height: 40px; }
  #maxh { height: 100px; max-height: 30px; }
  #grow { min-height: 60px; }
  #content { max-height: 15px; }
  #content span { display: block; height: 100px; }
  #min_wins { height: 10px; min-height: 40px; max-height: 20px; }
  #none { height: 70px; max-height: none; }
</style>
<div id="minh" data-expected-height="40"></div>
<div id="maxh" data-expected-height="30"></div>
<div id="grow" data-expected-height="60"></div>
<div id="content" data-expected-height="15"><span></span></div>
<div id="min_wins" data-expected-height="40"></div>
<div id="none" data-expected-height="70"></div>
"#,
    );
}

#[test]
fn min_and_max_size_follow_box_sizing() {
    check_layout(
        "min_max_box_sizing",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  div { padding: 10px; height: 10px; }
  /* the limits apply to the content box: 100 + 20 */
  #cb_max { width: 300px; max-width: 100px; }
  #cb_min { width: 10px; min-width: 100px; }
  /* the limits apply to the border box */
  #bb_max { box-sizing: border-box; width: 300px; max-width: 100px; }
  #bb_min { box-sizing: border-box; width: 10px; min-width: 100px; }
  #bb_min_h { box-sizing: border-box; min-height: 50px; }
</style>
<div id="cb_max" data-expected-width="120"></div>
<div id="cb_min" data-expected-width="120"></div>
<div id="bb_max" data-expected-width="100"></div>
<div id="bb_min" data-expected-width="100"></div>
<div id="bb_min_h" data-expected-height="50"></div>
"#,
    );
}

#[test]
fn min_and_max_size_in_flex_and_grid() {
    check_layout(
        "min_max_flex_grid",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  #flex { display: flex; }
  #flex div { height: 10px; }
  #f1 { flex: 1; max-width: 100px; }
  #f2 { width: 50px; flex-shrink: 1; min-width: 50px; }
  #grid { display: grid; grid-template-columns: 1fr 1fr; }
  #g1 { max-width: 80px; height: 10px; }
  #g2 { min-height: 40px; }
</style>
<div id="flex">
  <div id="f1" data-expected-width="100"></div>
  <div id="f2" data-expected-width="50"></div>
</div>
<div id="grid">
  <div id="g1" data-expected-width="80" data-expected-height="10"></div>
  <div id="g2" data-expected-width="200" data-expected-height="40"></div>
</div>
"#,
    );
}

#[test]
fn page_sized_columns_with_a_fixed_height_and_box_sizing() {
    // the layout of a two column page: a grid whose height is the page minus the header
    check_layout(
        "page_columns",
        r#"<!DOCTYPE html>
<style>
  @page { margin: 0; }
  body { margin: 0; width: 600px; }
  #header { height: 100px; }
  #cols { display: grid; grid-template-columns: 1fr 200px; height: 300px; }
  #main, #side { box-sizing: border-box; padding: 20px; min-height: 100px; }
</style>
<div id="header" data-expected-height="100"></div>
<div id="cols" data-expected-height="300">
  <div id="main" data-expected-width="400" data-expected-height="300"></div>
  <div id="side" data-expected-width="200" data-expected-height="300"></div>
</div>
"#,
    );
}

#[test]
fn tables_stay_border_box() {
    check_layout(
        "table_border_box",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; width: 400px; }
  table { border-collapse: separate; border-spacing: 0; width: 200px; padding: 10px; border: 5px solid black; }
</style>
<table data-expected-width="200"><tr><td>x</td></tr></table>
"#,
    );
}

/// `min-content`, `max-content`, `fit-content` and `stretch` as `width` and `height`.
#[test]
fn sizing_keywords_of_width_and_height() {
    check_layout(
        "keywords",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0 }
  .g { display: grid; grid-auto-flow: column; width: max-content }
  .f { display: flex; width: max-content }
  .g div, .f div, .b div { width: 50px; height: 10px }
  .b { width: max-content }
  .st { width: stretch; margin: 0 10px }
</style>
<div class="g" data-expected-width="100"><div></div><div></div></div>
<div class="f" data-expected-width="100"><div></div><div></div></div>
<div class="b" data-expected-width="50"><div></div></div>
<div class="b" style="width: fit-content" data-expected-width="50"><div></div></div>
<div style="width: 200px"><div style="width: fit-content" data-expected-width="50"><div style="width: 50px"></div></div></div>
<div class="st" data-offset-x="10" data-expected-height="0"></div>
<div style="height: 100px"><div style="height: stretch" data-expected-height="100"><div style="height: 20px"></div></div></div>"#,
    );
}

/// Pieces of 40px by 10px in boxes that `min-content` and the like limit. (The sizes are the ones in Chromium.)
fn check_limits(name: &str, css: &str, body: &str) {
    let html = format!(
        r#"<!DOCTYPE html>
<style>
  body {{ margin: 0; width: 200px; font-size: 0; line-height: 0 }}
  i {{ display: inline-block; vertical-align: top; width: 40px; height: 10px }}
{css}</style>
{body}"#
    );
    check_layout(name, &html);
}

/// The keywords in `min-width` and `max-width`. The content is between 40px and 120px wide.
#[test]
fn limits_inline() {
    check_limits(
        "limits_inline",
        r#"  .min { width: 10px } .max { width: 500px }
  .edges { padding: 0 5px; border: 1px solid } .bb { box-sizing: border-box }
"#,
        r#"<div class="min" style="min-width: min-content" data-expected-width="40" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="min" style="min-width: max-content" data-expected-width="120" data-expected-height="10"><i></i> <i></i> <i></i></div>
<div class="min" style="min-width: fit-content" data-expected-width="120"><i></i> <i></i> <i></i></div>
<div class="min" style="min-width: stretch" data-expected-width="200"><i></i> <i></i> <i></i></div>
<div class="max" style="max-width: min-content" data-expected-width="40"><i></i> <i></i> <i></i></div>
<div class="max" style="max-width: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div>
<div class="max" style="max-width: fit-content" data-expected-width="120"><i></i> <i></i> <i></i></div>
<div class="max" style="max-width: stretch; margin: 0 10px" data-expected-width="180"><i></i> <i></i> <i></i></div>
<div style="max-width: max-content; margin: 0 auto" data-offset-x="40" data-expected-width="120"><i></i> <i></i> <i></i></div>
<div style="width: 90px"><div class="min" style="min-width: fit-content" data-expected-width="90" data-expected-height="20"><i></i> <i></i> <i></i></div></div>
<div style="width: 30px"><div class="min" style="min-width: fit-content" data-expected-width="40"><i></i> <i></i> <i></i></div></div>
<div class="min edges" style="min-width: min-content" data-expected-width="52"><i></i> <i></i> <i></i></div>
<div class="min edges bb" style="min-width: min-content" data-expected-width="52"><i></i> <i></i> <i></i></div>
<div class="max edges bb" style="max-width: max-content" data-expected-width="132"><i></i> <i></i> <i></i></div>
<div class="max edges" style="max-width: stretch" data-expected-width="200"><i></i> <i></i> <i></i></div>
<div class="max bb" style="max-width: max-content; padding-left: 10%" data-expected-width="140"><i></i> <i></i> <i></i></div>
<div class="max" style="max-width: max-content; min-width: 150px" data-expected-width="150"><i></i> <i></i> <i></i></div>
<div class="max" style="max-inline-size: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div>"#,
    );
}

/// The keywords in `min-height` and `max-height` of boxes with a height. The content is 30px high.
#[test]
fn limits_block() {
    check_limits(
        "limits_block",
        r#"  .a > div { width: 40px }
  .min { height: 10px } .max { height: 500px }
"#,
        r#"<div class="a">
<div class="min" style="min-height: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="min" style="min-height: max-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="min" style="min-height: fit-content" data-offset-y="60" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="max" style="max-height: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="max" style="max-height: max-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="max" style="max-height: fit-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="min" style="min-height: min-content; padding: 5px 0" data-expected-height="40"><i></i> <i></i> <i></i></div>
<div class="min" style="min-height: min-content; padding: 5px 0; box-sizing: border-box" data-expected-height="40"><i></i> <i></i> <i></i></div>
<div class="min" style="min-height: min-content; max-height: 20px" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="max" style="max-height: min-content; min-height: 50px" data-expected-height="50"><i></i> <i></i> <i></i></div>
<div class="min" style="min-block-size: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div style="min-height: min-content; max-height: max-content" data-expected-height="30"><i></i> <i></i> <i></i></div>
</div>
<div style="height: 100px"><div style="min-height: stretch" data-expected-height="100"></div></div>
<div style="height: 100px; overflow: hidden"><div style="height: 300px; max-height: stretch; margin: 5px" data-expected-height="90"></div></div>
<div class="min" style="min-height: min-content" data-expected-height="30"><div style="height: 100%" data-expected-height="10"></div><div style="height: 20px"></div></div>"#,
    );
}

/// Floats, inline-blocks and absolutely positioned boxes.
#[test]
fn limits_shrink_to_fit() {
    check_limits(
        "limits_shrink_to_fit",
        r#"  .min { width: 10px; height: 5px } .f { float: left } .c { clear: both }
"#,
        r#"<div class="min f" style="min-width: min-content; min-height: min-content" data-expected-width="40" data-expected-height="30"><i></i> <i></i> <i></i></div>
<div class="f" style="max-width: min-content" data-offset-x="40" data-expected-width="40"><i></i> <i></i> <i></i></div>
<div class="c"></div>
<div data-expected-height="30"><div class="min" style="display: inline-block; min-width: min-content; min-height: min-content" data-expected-width="40" data-expected-height="30"><i></i> <i></i> <i></i></div></div>
<div class="f" style="width: 90px"><div style="display: inline-block; max-width: fit-content" data-expected-width="90" data-expected-height="20"><i></i> <i></i> <i></i></div></div>
<div class="c f" data-expected-width="120"><div class="min" style="min-width: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div></div>
<div class="c" style="position: relative; height: 50px">
<div class="min" style="position: absolute; min-width: max-content; min-height: min-content" data-expected-width="120" data-expected-height="10"><i></i> <i></i> <i></i></div>
<div style="position: absolute; inset: 0; max-width: min-content; max-height: max-content" data-expected-width="40" data-expected-height="30"><i></i> <i></i> <i></i></div>
</div>"#,
    );
}

/// The keywords for the items of a flex container, and as `flex-basis`.
#[test]
fn limits_flex() {
    check_limits(
        "limits_flex",
        r#"  .r { display: flex } .c { display: flex; flex-direction: column }
"#,
        r#"<div class="r"><div style="flex: 1; min-width: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div><div style="flex: 1" data-expected-width="80"></div></div>
<div class="r"><div style="flex: 1; max-width: min-content" data-expected-width="40"><i></i> <i></i> <i></i></div><div style="flex: 1" data-expected-width="160"></div></div>
<div class="r"><div style="flex: 0 0 min-content" data-expected-width="40"><i></i> <i></i> <i></i></div><div style="flex: 0 0 max-content" data-expected-width="120"><i></i> <i></i> <i></i></div></div>
<div class="r"><div style="flex-basis: content; width: 10px" data-expected-width="120"><i></i> <i></i> <i></i></div></div>
<div class="r" style="height: 100px"><div style="max-height: min-content" data-expected-height="10"><i></i> <i></i> <i></i></div><div data-expected-height="100"></div></div>
<div class="c" style="width: 40px; height: 40px"><div style="overflow: hidden; min-height: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div><div style="overflow: hidden" data-expected-height="10"><i></i> <i></i> <i></i></div></div>
<div class="c" style="width: 40px" data-expected-height="35"><div style="height: 5px; min-height: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div><div style="height: 5px"></div></div>
<div class="c" style="width: 40px; height: 90px"><div style="flex: 1; max-height: max-content" data-expected-height="30"><i></i> <i></i> <i></i></div><div style="flex: 1" data-expected-height="60"></div></div>"#,
    );
}

/// The keywords for the items of a grid. The tracks are as large as the limits make the items.
#[test]
fn limits_grid() {
    check_limits(
        "limits_grid",
        r#"  .g { display: grid }
"#,
        r#"<div class="g" style="grid-template-columns: 1fr 1fr"><div style="min-width: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div><div data-expected-width="80"></div></div>
<div class="g" style="grid-template-columns: 100px 100px"><div style="max-width: min-content" data-expected-width="40" data-expected-height="30"><i></i> <i></i> <i></i></div><div data-offset-x="100"></div></div>
<div class="g" style="grid-template-columns: 40px 40px" data-expected-height="30"><div style="height: 5px; min-height: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div><div data-expected-height="30"></div></div>
<div class="g" style="grid-template-columns: 40px; grid-template-rows: 80px"><div style="max-height: min-content" data-expected-height="30"><i></i> <i></i> <i></i></div></div>"#,
    );
}

/// A box with a keyword in another one, and in a vertical flow.
#[test]
fn limits_nested() {
    check_limits(
        "limits_nested",
        r#""#,
        r#"<div style="width: 10px; min-width: min-content" data-expected-width="120"><div style="width: 10px; min-width: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div></div>
<div style="height: 5px; min-height: min-content" data-expected-height="40"><div style="height: 5px; min-height: min-content; width: 40px" data-expected-height="30"><i></i> <i></i> <i></i></div><div style="height: 10px"></div></div>
<div style="float: left; width: 1px; min-width: max-content" data-expected-width="120"><div style="max-width: max-content" data-expected-width="120"><i></i> <i></i> <i></i></div></div>
<div style="clear: both; display: flex; flex-direction: column"><div style="height: 5px; min-height: min-content; display: flex; flex-direction: column" data-expected-height="30"><div style="height: 5px; min-height: min-content; width: 40px" data-expected-height="30"><i></i> <i></i> <i></i></div></div></div>
<div style="writing-mode: vertical-rl; height: 5px; min-height: min-content; width: 100px" data-expected-width="100" data-expected-height="10"><i></i> <i></i> <i></i></div>
<div style="writing-mode: vertical-rl; height: 5px; min-height: max-content; width: 100px" data-expected-height="30"><i></i> <i></i> <i></i></div>"#,
    );
}

/// Images: the limits are the natural size, or the height that belongs to the width.
#[test]
fn limits_images() {
    check_limits(
        "limits_images",
        r#"  img { display: block }
"#,
        r#"<img src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='100' height='50'/%3E" style="width: 5px; min-width: min-content" data-expected-width="100" data-expected-height="50">
<img src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='100' height='50'/%3E" style="width: 200px; max-width: max-content" data-expected-width="100" data-expected-height="50">
<img src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='100' height='50'/%3E" style="width: 100%; max-width: max-content" data-expected-width="100" data-expected-height="50">
<img src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='100' height='50'/%3E" style="width: 40px; height: 100px; max-height: min-content" data-expected-width="40" data-expected-height="20">
<img src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='100' height='50'/%3E" style="width: 25%; height: 100px; max-height: min-content" data-expected-width="50" data-expected-height="25">"#,
    );
}

/// Boxes that a page cuts are as high as without the keywords: the content decides both.
#[test]
fn limits_across_pages() {
    let layout = |name: &str, limits: &str, row: &str| {
        let lines = r#"<p><i></i><br><i></i><br><i></i></p>"#.repeat(12);
        let html = format!(
            r#"<!DOCTYPE html>
<style>
  @page {{ size: 200px 150px; margin: 10px }}
  body {{ margin: 0; font-size: 0; line-height: 0 }}
  p {{ margin: 0 0 5px }}
  i {{ display: inline-block; vertical-align: top; width: 40px; height: 10px; background: #00ff00 }}
  .k {{ border: 1px solid #ff0000; {limits} }}
</style>
<div class="k">{lines}</div>
<div style="display: grid"><div class="k">{lines}</div></div>
<div style="display: flex; flex-direction: column"><div class="k">{lines}</div><div class="k">{lines}</div></div>
<div style="display: flex"><div style="flex: 1; {row}">{lines}</div><div style="flex: 1; {row}">{lines}{lines}</div></div>"#
        );
        let dir = crate::common::tmp_dir(module_path!());
        let input = dir.join(format!("{name}.html"));
        std::fs::write(&input, html).unwrap();
        let output = common::umbruch()
            .unwrap()
            .args(["--dump-layout", "-"])
            .arg(&input)
            .arg(dir.join(format!("{name}.pdf")))
            .output()
            .unwrap();
        assert!(output.status.success());
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let without = layout("pages_without", "", "");
    assert!(without["css_paint_plan"]["pages"].as_array().unwrap().len() > 10);
    let with = layout(
        "pages_with",
        "min-height: min-content; max-height: max-content; min-width: min-content",
        "min-height: min-content",
    );
    assert_eq!(with, without);
}

/// Each box measures its content before it is laid out: that may not double the work with every level.
#[test]
fn limits_in_deep_boxes() {
    for (display, width, height) in [
        ("block", 120, 10),
        ("inline-block", 120, 10),
        ("flex", 120, 10),
        ("grid", 40, 30),
    ] {
        let open = format!(
            r#"<div style="display: {display}; height: 5px; min-height: min-content; width: 5px; min-width: max-content" data-expected-width="{width}" data-expected-height="{height}">"#
        );
        let body = format!(
            "{}{}{}",
            open.repeat(30),
            "<i></i><i></i><i></i>",
            "</div>".repeat(30)
        );
        check_limits(&format!("deep_{display}"), "", &body);
    }
}
