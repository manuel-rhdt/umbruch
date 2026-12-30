//! Layout tests for `position: absolute` that are easier to express against the layout dump than
//! with `data-expected-*` attributes, for example because they involve several pages.

use crate::common;

use serde_json::Value;

fn dump(name: &str, html: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{}.html", name));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg(format!("--font-dir={}", common::wpt_fonts().display()))
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("absolute__{}.pdf", name)))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
    if node["id"] == id {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| find(child, id))
}

fn border_box(dump: &Value, id: &str) -> (i64, f64, f64, f64, f64) {
    let node = find(&dump["document"], id).unwrap_or_else(|| panic!("no element with id {}", id));
    let b = &node["border_box"];
    (
        node["page"].as_i64().unwrap(),
        b["x"].as_f64().unwrap(),
        b["y"].as_f64().unwrap(),
        b["width"].as_f64().unwrap(),
        b["height"].as_f64().unwrap(),
    )
}

#[test]
fn box_with_static_position_stays_on_the_page_of_its_flow() {
    // six blocks of 300px do not fit on one page
    let blocks: String = (0..6)
        .map(|i| {
            format!(
                r#"<div id="block{i}" style="height: 300px; background: #ddd">
                     <div id="abs{i}" style="position: absolute; width: 50px; height: 20px; background: blue"></div>
                   </div>"#
            )
        })
        .collect();
    let dump = dump(
        "abs_static_pagination",
        &format!("<style>body {{ margin: 0 }}</style>{}", blocks),
    );

    let pages: Vec<i64> = (0..6)
        .map(|i| border_box(&dump, &format!("block{}", i)).0)
        .collect();
    assert!(
        pages[0] == 0 && pages[5] > 0,
        "the blocks should end up on different pages: {:?}",
        pages
    );

    // every box is where its static position is: at the top left corner of its block
    for i in 0..6 {
        let block = border_box(&dump, &format!("block{}", i));
        let abs = border_box(&dump, &format!("abs{}", i));
        assert_eq!(
            (abs.0, abs.1, abs.2),
            (block.0, block.1, block.2),
            "box {}",
            i
        );
    }
}

#[test]
fn box_with_explicit_offsets_is_placed_on_the_first_page() {
    let blocks: String = (0..6)
        .map(|_| r#"<div style="height: 300px"></div>"#)
        .collect();
    let dump = dump(
        "abs_explicit_first_page",
        &format!(
            r#"<style>body {{ margin: 0 }}</style>
               <div id="first" style="height: 1px"></div>{}
               <div id="abs" style="position: absolute; left: 10px; top: 20px; width: 5px; height: 5px"></div>"#,
            blocks
        ),
    );
    let first = border_box(&dump, "first");
    let abs = border_box(&dump, "abs");
    assert_eq!(abs.0, 0, "the box is placed on the first page");
    // relative to the content area of the first page
    assert_eq!((abs.1 - first.1, abs.2 - first.2), (10.0, 20.0));
}

#[test]
fn absolute_boxes_do_not_take_up_space_in_the_flow() {
    let dump = dump(
        "abs_out_of_flow",
        r#"<style>body { margin: 0 }</style>
           <div id="a" style="height: 10px"></div>
           <div id="abs" style="position: absolute; height: 500px"></div>
           <div id="b" style="height: 10px"></div>"#,
    );
    let (_, _, a_y, _, _) = border_box(&dump, "a");
    let (_, _, b_y, _, _) = border_box(&dump, "b");
    let (_, _, abs_y, _, abs_h) = border_box(&dump, "abs");
    assert_eq!(b_y - a_y, 10.0);
    assert_eq!(abs_h, 500.0);
    // static position: directly below `a`
    assert_eq!(abs_y - a_y, 10.0);
}

#[test]
fn display_inline_is_blockified() {
    let dump = dump(
        "abs_blockified",
        r#"<style>body { margin: 0 }</style>
           <span id="s" style="position: absolute; left: 0; top: 0; width: 40px; height: 30px; background: red"></span>"#,
    );
    let (_, _, _, w, h) = border_box(&dump, "s");
    assert_eq!((w, h), (40.0, 30.0));
}

#[test]
fn an_absolutely_positioned_box_in_an_inline_block_is_placed_in_the_positioned_ancestor() {
    let dump = dump(
        "in_inline_block",
        r#"<style>body { margin: 0 } .host { display: inline-block; width: 100px; height: 40px; margin-left: 50px }
           #abs { position: absolute; left: 10px; top: 5px; width: 20px; height: 10px }</style>
           <div id=cb style="position: relative; margin-left: 30px; height: 200px">
             <div class=host><span id=abs></span></div></div>
           <div class=host><span id=abs2 style="position: absolute; left: 10px; top: 5px; width: 20px; height: 10px"></span></div>"#,
    );
    // the inline-block is not the containing block: the positioned ancestor is
    let (_, cb_x, cb_y, ..) = border_box(&dump, "cb");
    let (_, x, y, width, height) = border_box(&dump, "abs");
    assert_eq!((width, height), (20.0, 10.0));
    assert_eq!((x - cb_x, y - cb_y), (10.0, 5.0));
    // with none, the initial containing block is: the content area of the page
    let (_, x2, ..) = border_box(&dump, "abs2");
    assert_eq!(x2, cb_x - 30.0 + 10.0);
}

#[test]
fn a_formula_with_an_absolute_position_in_an_inline_block_does_not_abort_the_document() {
    for position in ["absolute", "fixed"] {
        let dump = dump(
            &format!("math_in_inline_block_{position}"),
            &format!(
                r#"<div style="display:inline-block"><math style="position:{position}"><mi>x</mi></math></div>"#
            ),
        );
        assert!(dump["document"].is_object());
    }
}

const SQUARES: &str = "<style>@page { size: 400px 300px; margin: 0 } \
    body { margin: 0; font: 16px/20px Ahem } .a { position: absolute; width: 10px; height: 10px }</style>";

fn dump_squares(name: &str, body: &str) -> Value {
    dump(name, &format!("{SQUARES}{body}"))
}

#[test]
fn a_box_with_a_vertical_offset_keeps_its_horizontal_static_position() {
    // the box is laid out with the first page, but its `left` is `auto`: the content edge of the
    // block that it is in, wherever that is
    let dump = dump_squares(
        "static_x_of_pinned",
        r#"<div style="max-width: 200px; margin: 0 auto; padding-left: 5%">
             <div id=ltr class=a style="bottom: 0"></div>
             <div dir=rtl style="margin-left: 20px; margin-right: 7px; border-right: 3px solid">
               <div id=rtl class=a style="top: 5px"></div></div></div>"#,
    );
    // 200px of content and 20px of padding in the middle of 400px: 90 to 310
    let (_, x, y, ..) = border_box(&dump, "ltr");
    assert_eq!((x, y), (110.0, 290.0));
    let (_, x, y, ..) = border_box(&dump, "rtl");
    assert_eq!((x, y), (310.0 - 7.0 - 3.0 - 10.0, 5.0));
}

#[test]
fn the_static_position_in_a_right_to_left_block_is_at_the_right() {
    let dump = dump_squares(
        "static_x_rtl",
        r#"<div dir=rtl style="padding-left: 10%"><div id=block style="margin-left: 20px; width: 50%">
             <div id=in_block class=a></div><div>x</div></div>
             <p id=text>xx<span id=in_text class=a></span></p></div>
           <div dir=rtl style="position: relative; padding-right: 9px"><div id=in_positioned class=a></div></div>"#,
    );
    for (outer, inner) in [("block", "in_block"), ("text", "in_text")] {
        let (_, x, _, width, _) = border_box(&dump, outer);
        assert_eq!(border_box(&dump, inner).1, x + width - 10.0, "{inner}");
    }
    assert_eq!(border_box(&dump, "in_positioned").1, 400.0 - 9.0 - 10.0);
}

#[test]
fn the_static_position_in_text_is_at_the_line_that_the_box_is_behind() {
    // two words on a line
    let dump = dump_squares(
        "static_y_in_text",
        r#"<div style="width: 160px">
             <div id=p1>xxxx xxxx xxxx <span id=inline class=a></span>xxxx xxxx</div>
             <div id=p2>xxxx xxxx xxxx <div id=block class=a></div>xxxx xxxx</div>
             <div id=p3><div id=first class=a></div>xxxx</div>
             <div id=p4>xxxx<br> <span id=br class=a></span></div>
             <div id=p6>xxxx<br><span id=before class=a></span>xxxx<br><div id=after class=a></div>xxxx</div>
             <div id=p5>xxxx<div id=mixed class=a></div><div>xxxx</div></div></div>"#,
    );
    let below = |paragraph: &str, id: &str| border_box(&dump, id).2 - border_box(&dump, paragraph).2;
    // an inline-level box is on the line, and a block-level one is below it
    assert_eq!(below("p1", "inline"), 20.0);
    assert_eq!(below("p2", "block"), 40.0);
    assert_eq!(below("p3", "first"), 0.0);
    assert_eq!(below("p4", "br"), 20.0);
    assert_eq!((below("p6", "before"), below("p6", "after")), (20.0, 40.0));
    assert_eq!(below("p5", "mixed"), 20.0);
    // and it does not split the paragraph
    assert_eq!(border_box(&dump, "p2").4, 60.0);
}

#[test]
fn an_absolutely_positioned_internal_table_box_is_a_block() {
    for display in ["table-column", "table-column-group", "table-row", "table-cell", "table-caption"] {
        let dump = dump_squares(
            &format!("blockified_{display}"),
            &format!(r#"<div style="display: table"><div id=abs class=a style="display: {display}; left: 7px; top: 9px"></div></div>"#),
        );
        assert_eq!(border_box(&dump, "abs"), (0, 7.0, 9.0, 10.0, 10.0), "{display}");
    }
}

#[test]
fn the_containing_block_of_a_fixed_box_is_the_page() {
    let dump = dump_squares(
        "fixed_in_positioned",
        r#"<style>.f { position: fixed; width: 10px; height: 10px } .box { width: 80px; height: 40px }</style>
           <div class=box style="position: absolute; left: 60px; top: 20px"><div id=in_absolute class=f style="right: 0; bottom: 0"></div></div>
           <div class=box style="position: relative; left: 60px; overflow: hidden"><div id=in_relative class=f style="left: 3px; top: 4px"></div></div>
           <div class=box dir=rtl style="position: relative; left: 60px"><div id=in_rtl class=f style="left: 5px; top: 6px"></div></div>
           <div class=box style="position: relative; display: grid"><div id=in_grid class=f style="right: 7px; bottom: 8px"></div></div>
           <div><span style="position: relative; display: inline-block">x<span id=in_inline_block class=f style="right: 9px; top: 1px"></span></span></div>"#,
    );
    // (the page is 400px wide and 300px high)
    assert_eq!(border_box(&dump, "in_absolute"), (0, 390.0, 290.0, 10.0, 10.0));
    assert_eq!(border_box(&dump, "in_relative"), (0, 3.0, 4.0, 10.0, 10.0));
    assert_eq!(border_box(&dump, "in_rtl"), (0, 5.0, 6.0, 10.0, 10.0));
    assert_eq!(border_box(&dump, "in_grid"), (0, 383.0, 282.0, 10.0, 10.0));
    assert_eq!(border_box(&dump, "in_inline_block"), (0, 381.0, 1.0, 10.0, 10.0));
}

#[test]
fn a_fixed_box_without_offsets_stays_where_it_is() {
    let dump = dump_squares(
        "fixed_static_position",
        r#"<style>.f { position: fixed; width: 10px; height: 10px }</style><div style="break-after: page">x</div>
           <div style="position: relative; left: 60px; width: 80px">x<div id=both class=f></div><div id=vertical class=f style="right: 0"></div></div>"#,
    );
    assert_eq!(border_box(&dump, "both"), (1, 60.0, 20.0, 10.0, 10.0));
    assert_eq!(border_box(&dump, "vertical"), (1, 390.0, 20.0, 10.0, 10.0));
}

#[test]
fn a_box_with_a_transform_contains_its_fixed_boxes() {
    // https://www.w3.org/TR/css-transforms-1/#transform-rendering
    let dump = dump_squares(
        "fixed_in_transform",
        r#"<style>.f { position: fixed; width: 10px; height: 10px }</style>
           <div style="position: absolute; left: 60px; top: 20px; width: 80px; height: 40px; transform: rotate(0deg)">
             <div><div id=f class=f style="right: 0; bottom: 0"></div></div></div>"#,
    );
    assert_eq!(border_box(&dump, "f"), (0, 130.0, 50.0, 10.0, 10.0));
}
