//! `white-space`: what happens to spaces and new lines, and whether the lines wrap.
//!
//! | value      | new lines | spaces   | wrapping |
//! | ---------- | --------- | -------- | -------- |
//! | `normal`   | collapse  | collapse | yes      |
//! | `nowrap`   | collapse  | collapse | no       |
//! | `pre`      | keep      | keep     | no       |
//! | `pre-wrap` | keep      | keep     | yes      |
//! | `pre-line` | keep      | collapse | yes      |
//!
//! `break-spaces` is `pre-wrap` whose spaces do not hang at the end of a line, but wrap.

use crate::common;

use serde_json::Value;

fn dump(name: &str, html: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("white_space_values__{name}.html"));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("white_space_values__{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
    if node["id"] == id {
        return Some(node);
    }
    node["children"].as_array()?.iter().find_map(|child| find(child, id))
}

fn measure(dump: &Value, id: &str, side: &str) -> f64 {
    find(&dump["document"], id).unwrap()["border_box"][side].as_f64().unwrap()
}

/// The height of a div of `width` px that has `text` with the white space `value`. The lines are
/// 20px high.
fn height(value: &str, width: u32, text: &str) -> f64 {
    let name = format!("height_{}_{}_{}", value, width, text.len());
    let html = format!(
        r#"<!DOCTYPE html><style>body {{ margin: 0; font: 16px/20px sans-serif }}</style><div id="d" style="width: {width}px; white-space: {value}">{text}</div>"#
    );
    measure(&dump(&name, &html), "d", "height")
}

const LONG: &str = "the quick brown fox jumps over the lazy dog";

#[test]
fn new_lines_are_line_breaks_in_the_preserving_values_only() {
    let text = "one\ntwo\nthree";
    assert_eq!(height("normal", 400, text), 20.0);
    assert_eq!(height("nowrap", 400, text), 20.0);
    for value in ["pre", "pre-wrap", "pre-line"] {
        assert_eq!(height(value, 400, text), 60.0, "{value}");
    }
}

#[test]
fn the_wrapping_values_wrap_and_pre_does_not() {
    // 100px is much narrower than the text
    assert!(height("normal", 100, LONG) >= 60.0);
    assert_eq!(height("pre", 100, LONG), 20.0);
    assert_eq!(height("nowrap", 100, LONG), 20.0);
    assert_eq!(height("pre-wrap", 100, LONG), height("normal", 100, LONG));
    assert_eq!(height("pre-line", 100, LONG), height("normal", 100, LONG));
}

#[test]
fn lines_with_new_lines_wrap_too() {
    // two paragraphs, each wrapping to the same number of lines as it does alone
    let one = height("pre-wrap", 100, LONG);
    assert_eq!(height("pre-wrap", 100, &format!("{LONG}\n{LONG}")), 2.0 * one);
    assert_eq!(height("pre-line", 100, &format!("{LONG}\n{LONG}")), 2.0 * one);
}

fn inline_width(value: &str, text: &str) -> f64 {
    let name = format!("width_{}_{}", value, text.len());
    let html = format!(
        r#"<!DOCTYPE html><style>body {{ margin: 0; font: 16px/20px sans-serif }}</style><span id="s" style="white-space: {value}; display: inline-block">{text}</span>"#
    );
    measure(&dump(&name, &html), "s", "width")
}

#[test]
fn spaces_are_kept_by_pre_and_pre_wrap_and_collapsed_by_the_others() {
    let text = "a          b";
    let collapsed = inline_width("normal", text);
    assert_eq!(inline_width("pre-line", text), collapsed);
    assert_eq!(inline_width("nowrap", text), collapsed);
    let kept = inline_width("pre", text);
    assert!(kept > collapsed + 30.0, "{kept} {collapsed}");
    assert_eq!(inline_width("pre-wrap", text), kept);
}

#[test]
fn pre_line_removes_the_spaces_around_new_lines() {
    // "a \n b" is two lines "a" and "b": as wide as the wider of the two, which is one letter
    let around = inline_width("pre-line", "a   \n   b");
    let plain = inline_width("pre-line", "a\nb");
    assert!((around - plain).abs() < 0.01, "{around} {plain}");
    // pre-wrap keeps them
    assert!(inline_width("pre-wrap", "a   \n   b") > plain + 10.0);
}

/// The `(x, width)` of the lines of `body` set in Ahem, whose letters and spaces are 20px wide.
fn lines(name: &str, style: &str, body: &str) -> Vec<(f64, f64)> {
    // (a file of its own for every test: they run at the same time)
    let font = format!("{name}.ttf");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt/fonts/Ahem.ttf"),
        crate::common::tmp_dir(module_path!()).join(&font),
    )
    .unwrap();
    let dump = dump(
        name,
        &format!(
            "<!DOCTYPE html><style>@font-face {{ font-family: A; src: url({font}) }} \
             @page {{ size: 400px; margin: 0 }} \
             body {{ margin: 0; font: 20px/20px A }} div {{ {style} }}</style><div>{body}</div>",
        ),
    );
    dump["fragment_tree"]["fragments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fragment| fragment["kind"] == "line")
        .map(|line| (line["rect"][0].as_f64().unwrap().round(), line["rect"][2].as_f64().unwrap().round()))
        .collect()
}

#[test]
fn preserved_spaces_hang_at_the_end_of_a_line_that_wraps() {
    let style = "width: 80px; text-align: right; white-space: pre-wrap";
    assert_eq!(lines("hang_wrap", style, "xx    xx"), [(40.0, 40.0), (40.0, 40.0)]);
    // spaces of more than one element are one sequence
    assert_eq!(lines("hang_spans", style, "xx <span> </span><span>  </span>xx"), [(40.0, 40.0), (40.0, 40.0)]);
}

#[test]
fn preserved_spaces_in_front_of_a_forced_break_hang_only_if_they_do_not_fit() {
    let style = "width: 80px; text-align: right; white-space: pre-wrap";
    // one space fits; of the three in the second line, two do
    assert_eq!(lines("hang_forced", style, "xx \nxx   \nx"), [(20.0, 60.0), (0.0, 80.0), (60.0, 20.0)]);
    assert_eq!(lines("hang_end", style, "xx "), [(20.0, 60.0)]);
    assert_eq!(lines("hang_full", style, "xxxx  \nxxxx  "), [(0.0, 80.0), (0.0, 80.0)]);
}

#[test]
fn break_spaces_wraps_behind_every_space() {
    let style = "width: 60px; white-space: break-spaces";
    assert_eq!(lines("break_spaces", style, "xx    xx"), [(0.0, 60.0), (0.0, 60.0), (0.0, 40.0)]);
    // the spaces are a part of the intrinsic sizes
    let widths = |width: &str| lines(&format!("break_spaces_{width}"), &format!("width: {width}; white-space: break-spaces"), "xx  ");
    assert_eq!(widths("max-content"), [(0.0, 80.0)]);
    assert_eq!(widths("min-content"), [(0.0, 60.0), (0.0, 20.0)]);
}

#[test]
fn an_ideographic_space_hangs_and_makes_no_line_of_its_own() {
    let style = "width: 50px; text-align: right";
    assert_eq!(lines("ideographic", style, "xx&#x3000;&#x3000;xx"), [(10.0, 40.0), (10.0, 40.0)]);
}

#[test]
fn a_collapsed_space_in_front_of_a_break_is_not_part_of_a_nowrap_line() {
    let style = "width: 100px; text-align: right; white-space: nowrap";
    assert_eq!(lines("nowrap_br", style, "xx <br>xx"), [(60.0, 40.0), (60.0, 40.0)]);
}

#[test]
fn tabs_go_to_the_next_tab_stop() {
    // the stops are 80px apart; the lines are as wide as what is on them
    let style = "white-space: pre; width: max-content; tab-size: 4";
    assert_eq!(lines("tab_stops", style, "x\nx\tx\nxxx\tx\nxxxx\tx"), [(0.0, 20.0), (0.0, 100.0), (0.0, 100.0), (0.0, 180.0)]);
    assert_eq!(lines("tab_default", "white-space: pre", "\tx"), [(0.0, 180.0)]);
    assert_eq!(lines("tab_length", "white-space: pre; tab-size: 50px", "x\tx\tx"), [(0.0, 120.0)]);
    assert_eq!(lines("tab_zero", "white-space: pre; tab-size: 0", "x\tx"), [(0.0, 40.0)]);
    // half a `ch` is the narrowest tab
    assert_eq!(lines("tab_narrow", "white-space: pre; tab-size: 25px", "x\tx"), [(0.0, 70.0)]);
    // the indent and the boxes in front of a tab count
    assert_eq!(lines("tab_indent", "white-space: pre; tab-size: 4; text-indent: 40px", "x\tx"), [(40.0, 60.0)]);
    let boxes = "<i style='display: inline-block; width: 50px'></i>\tx";
    assert_eq!(lines("tab_box", "white-space: pre; tab-size: 4", boxes)[0], (0.0, 100.0));
}

#[test]
fn the_stops_of_a_tab_are_those_of_the_line_that_it_is_on() {
    // the second line starts at the `y`, and its tab ends at 80px
    let style = "white-space: pre-wrap; width: 160px; tab-size: 4";
    assert_eq!(lines("tab_wrapped", style, "xxxxx yyy\txx"), [(0.0, 100.0), (0.0, 120.0)]);
    // tabs at the end of a line hang
    assert_eq!(lines("tab_hangs", "white-space: pre-wrap; width: 60px; tab-size: 4", "xx\t\txx"), [(0.0, 40.0), (0.0, 40.0)]);
    // a tab in `pre` text does not make one space of the spaces around it
    let style = "width: 75px; tab-size: 4";
    let text = "x <span style='white-space: pre'>\t</span> x";
    assert_eq!(lines("tab_pre", style, text), [(0.0, 20.0), (0.0, 80.0), (0.0, 20.0)]);
}

#[test]
fn text_align_last_aligns_the_last_line_and_lines_in_front_of_forced_breaks() {
    let text = "xx xx<br>xx xx xx";
    let of = |name: &str, align: &str| lines(name, &format!("width: 130px; {align}"), text);
    assert_eq!(of("last_auto", "text-align: right"), [(30.0, 100.0), (30.0, 100.0), (90.0, 40.0)]);
    assert_eq!(of("last_center", "text-align-last: center"), [(15.0, 100.0), (0.0, 100.0), (45.0, 40.0)]);
    assert_eq!(of("last_justify", "text-align-last: justify"), [(0.0, 130.0), (0.0, 100.0), (0.0, 130.0)]);
    assert_eq!(of("last_right", "text-align: justify; text-align-last: right"), [(30.0, 100.0), (0.0, 130.0), (90.0, 40.0)]);
    assert_eq!(of("last_all", "text-align: justify-all"), [(0.0, 130.0), (0.0, 130.0), (0.0, 130.0)]);
}

#[test]
fn line_break_anywhere_breaks_around_every_character() {
    let style = "width: 80px; line-break: anywhere";
    // the lines are filled, also in front of punctuation and next to no-break characters
    assert_eq!(lines("anywhere", style, "xx xxxx.x"), [(0.0, 80.0), (0.0, 80.0), (0.0, 20.0)]);
    assert_eq!(lines("anywhere_nbsp", style, "xxxx&nbsp;xxx"), [(0.0, 80.0), (0.0, 80.0)]);
    assert_eq!(lines("anywhere_spans", style, "xxx<span>xx</span>x"), [(0.0, 80.0), (0.0, 40.0)]);
    // without hyphens
    let hyphens = "width: 80px; line-break: anywhere; hyphens: manual";
    assert_eq!(lines("anywhere_shy", hyphens, "xx&shy;xxx"), [(0.0, 80.0), (0.0, 20.0)]);
    // a line can start with a space that is kept
    assert_eq!(lines("anywhere_spaces", &format!("{style}; white-space: break-spaces"), "xxxx xx"), [(0.0, 80.0), (0.0, 60.0)]);
    // `nowrap` text does not wrap
    assert_eq!(lines("anywhere_nowrap", &format!("{style}; white-space: nowrap"), "xxxxxx"), [(0.0, 120.0)]);
    // the narrowest that the text can be is a character
    assert_eq!(lines("anywhere_min", "width: min-content; line-break: anywhere", "xxx").len(), 3);
    // the text around it keeps its own rules: no break at its edges
    let around = "xx<span style='line-break: anywhere'>xx</span>.";
    assert_eq!(lines("anywhere_around", "width: 60px", around), [(0.0, 60.0), (0.0, 40.0)]);
    // the padding of an inline box stays with its text
    let padded = "xxx<span style='padding: 0 10px'>xx</span>x";
    assert_eq!(lines("anywhere_padding", "width: 75px; line-break: anywhere", padded), [(0.0, 60.0), (0.0, 60.0), (0.0, 20.0)]);
    // an invisible character does not make a line
    assert_eq!(lines("anywhere_joiner", "width: 15px; line-break: anywhere", "x&#x2060;x"), [(0.0, 20.0), (0.0, 20.0)]);
}

#[test]
fn letter_spacing_is_only_between_the_characters_of_a_line() {
    let spaced = "width: 200px; letter-spacing: 20px";
    let right = format!("{spaced}; text-align: right");
    // no half of it at the edges of the line, also with an element there
    assert_eq!(lines("spacing_right", &right, "xxx"), [(100.0, 100.0)]);
    assert_eq!(lines("spacing_span", &right, "<span>x</span>x<b></b>"), [(140.0, 60.0)]);
    assert_eq!(lines("spacing_one", &right, "x"), [(180.0, 20.0)]);
    // the lines fit as many characters as they can without it
    assert_eq!(lines("spacing_fits", "width: 100px; letter-spacing: 20px; line-break: anywhere", "xxxxxx"), [(0.0, 100.0); 2]);
    assert_eq!(lines("spacing_words", "width: 60px; letter-spacing: 20px", "xx xx<br>x"), [(0.0, 60.0), (0.0, 60.0), (0.0, 20.0)]);
    // the width of the content does not have it either
    assert_eq!(lines("spacing_max", "width: max-content; letter-spacing: 20px", "xx"), [(0.0, 60.0)]);
    assert_eq!(lines("spacing_min", "width: min-content; letter-spacing: 20px", "xx xxx"), [(0.0, 60.0), (0.0, 100.0)]);
    // an empty line does not lose the spacing of the next one
    assert_eq!(lines("spacing_empty", "white-space: pre; width: max-content; letter-spacing: 20px", "x\n\nx"), [(0.0, 20.0), (0.0, 0.0), (0.0, 20.0)]);
    // the average of the two between elements, and percentages of the font size
    assert_eq!(lines("spacing_average", "width: max-content", "x<span style='letter-spacing: 100%'>xx</span>x"), [(0.0, 120.0)]);
    // the padding of an element at the edge stays
    assert_eq!(lines("spacing_padding", "width: max-content; letter-spacing: 20px", "<span style='padding: 0 10px'>xx</span>"), [(0.0, 80.0)]);
    // a hyphen ends the line without it
    assert_eq!(lines("spacing_hyphen", "width: 100px; letter-spacing: 20px; hyphenate-character: '-'", "xx&shy;xxx"), [(0.0, 100.0), (0.0, 100.0)]);
}

#[test]
fn inline_blocks_have_the_width_of_their_sizing_keyword() {
    // the lines of the box, without the line that it is on (which is the last one)
    let widths = |name: &str, room: u32, style: &str| {
        let body = format!("<span style='display: inline-block; {style}'>xx xxx</span>");
        let mut lines = lines(name, &format!("width: {room}px"), &body);
        let (_, outer) = lines.pop().unwrap();
        (lines.iter().map(|line| line.1).collect::<Vec<_>>(), outer)
    };
    let one = || vec![120.0];
    let two = || vec![40.0, 60.0];
    assert_eq!(widths("keyword_min", 200, "width: min-content"), (two(), 60.0));
    assert_eq!(widths("keyword_max", 50, "width: max-content"), (one(), 120.0));
    assert_eq!(widths("keyword_fit_wide", 200, "width: fit-content"), (one(), 120.0));
    assert_eq!(widths("keyword_fit_narrow", 100, "width: fit-content"), (two(), 100.0));
    // the padding is around the content, and the limits hold
    assert_eq!(widths("keyword_padding", 200, "width: min-content; padding: 0 5px; box-sizing: border-box"), (two(), 70.0));
    assert_eq!(widths("keyword_limit", 200, "width: min-content; min-width: 90px"), (two(), 90.0));
    for display in ["inline-table", "inline-flex", "inline-grid"] {
        let style = format!("display: {display}; width: min-content");
        assert_eq!(widths(&format!("keyword_{display}"), 200, &style), (two(), 60.0), "{display}");
    }
}

#[test]
fn text_indent_can_hang_and_apply_to_each_line() {
    let starts = |name: &str, style: &str, body: &str| {
        lines(name, &format!("width: 100px; {style}"), body).iter().map(|line| line.0).collect::<Vec<_>>()
    };
    // three lines: the second starts at a soft break and the third behind a forced one
    let body = "xx xxxx<br>xx";
    assert_eq!(starts("indent_plain", "text-indent: 20px", body), [20.0, 0.0, 0.0]);
    assert_eq!(starts("indent_each", "text-indent: 20px each-line", body), [20.0, 0.0, 20.0]);
    assert_eq!(starts("indent_hanging", "text-indent: hanging 20px", body), [0.0, 20.0, 20.0]);
    assert_eq!(starts("indent_both", "text-indent: each-line 20% hanging", body), [0.0, 20.0, 0.0]);
    // the values are not valid
    assert_eq!(starts("indent_no_length", "text-indent: hanging", body), [0.0, 0.0, 0.0]);
    assert_eq!(starts("indent_twice", "text-indent: 20px hanging hanging", body), [0.0, 0.0, 0.0]);

    // the indented lines have less room, and are aligned in it
    assert_eq!(starts("indent_room", "text-indent: 40px hanging", "xx xx xx xx"), [0.0, 40.0, 40.0]);
    assert_eq!(starts("indent_center", "text-indent: 40px hanging; text-align: center", "xxxxx x"), [0.0, 60.0]);
    // from the right edge in right-to-left text
    let rtl = lines("indent_rtl", "width: 100px; direction: rtl; text-indent: 20px hanging", "xxxx xx");
    assert_eq!(rtl, [(20.0, 80.0), (40.0, 40.0)]);
    // the width of the content has it
    assert_eq!(lines("indent_min", "width: min-content; text-indent: 20px hanging; text-align: right", "xx xx"), [(20.0, 40.0), (20.0, 40.0)]);
    assert_eq!(lines("indent_max", "width: max-content; text-indent: 20px each-line; text-align: right", "x<br>xx"), [(40.0, 20.0), (20.0, 40.0)]);
}

#[test]
fn text_behind_a_block_goes_on_without_the_indent_of_a_first_line() {
    let starts = |name: &str, style: &str, body: &str| {
        lines(name, style, body).iter().map(|line| line.0).collect::<Vec<_>>()
    };
    let body = "x<p style='margin: 0; text-indent: 0'>x</p>x";
    assert_eq!(starts("behind_plain", "text-indent: 20px", body), [20.0, 0.0, 0.0]);
    assert_eq!(starts("behind_nested", "text-indent: 20px", &format!("<span>{body}</span>")), [20.0, 0.0, 0.0]);
    assert_eq!(starts("behind_hanging", "text-indent: 20px hanging", body), [0.0, 0.0, 20.0]);
    assert_eq!(starts("behind_each", "text-indent: 20px each-line", body), [20.0, 0.0, 20.0]);
    // a box that is not in the flow is not in front of the text
    let out = "<p style='margin: 0; position: absolute; top: 200px'></p>x";
    assert_eq!(starts("behind_absolute", "text-indent: 20px", out), [20.0]);
}

#[test]
fn line_feeds_between_chinese_and_japanese_characters_are_no_spaces() {
    // (every character of the font is as wide as the line is high, also the space)
    let width = |name: &str, body: &str| {
        let lines = lines(name, "", body);
        assert_eq!(lines.len(), 1, "{body}");
        lines[0].1 / 20.0
    };
    let removed = [
        "中\n文",
        "中 \n  \n 文",
        "<b>中</b>\n<i>文</i>",
        "<b>中\n</b> <i>文</i>",
        "中 <b>\n文</b>",
        "中\n<!-- note --><b> 文</b>",
        "中<b> </b><b>\n</b>文",
        "中\n<span style='white-space: pre'>文</span>",
        "x&#x200B;<b>\nx</b>",
    ];
    for (index, body) in removed.into_iter().enumerate() {
        let characters = if body.contains("200B") { width("feed_zero", "x&#x200B;x") } else { 2.0 };
        assert_eq!(width(&format!("feed_removed_{index}"), body), characters, "{body}");
    }
    let kept = [
        "中 文",
        "<b>中</b> <i>文</i>",
        "x\nx",
        "<b>中</b>\n<i>x</i>",
        "中\n<span style='white-space: pre'> 文</span>",
    ];
    for (index, body) in kept.into_iter().enumerate() {
        let spaces = if body.contains("> 文") { 4.0 } else { 3.0 };
        assert_eq!(width(&format!("feed_kept_{index}"), body), spaces, "{body}");
    }
    // a box between them is not text
    let boxed = "中\n<span style='display: inline-block; width: 20px'></span>\n文";
    assert_eq!(width("feed_box", boxed), 5.0);
}

#[test]
fn line_break_strictness_depends_on_the_language() {
    let starts = |name: &str, style: &str, lang: &str, body: &str| {
        let body = format!("<span lang='{lang}'>{body}</span>");
        lines(name, &format!("width: 60px; {style}"), &body).iter().map(|line| line.1 / 20.0).collect::<Vec<_>>()
    };
    // small kana: the character in front of it goes with it to the next line
    assert_eq!(starts("strict_auto", "", "ja", "字字字っ字"), [2.0, 3.0]);
    assert_eq!(starts("strict_strict", "line-break: strict", "ja", "字字字っ字"), [2.0, 3.0]);
    assert_eq!(starts("strict_normal", "line-break: normal", "ja", "字字字っ字"), [2.0, 3.0]);
    assert_eq!(starts("strict_loose", "line-break: loose", "ja", "字字字っ字"), [3.0, 2.0]);
    // a wave dash
    assert_eq!(starts("strict_wave_ja", "line-break: normal", "ja", "字字字〜字"), [3.0, 2.0]);
    assert_eq!(starts("strict_wave_zh", "line-break: normal", "zh-Hant", "字字字〜字"), [3.0, 2.0]);
    assert_eq!(starts("strict_wave_ko", "line-break: normal", "ko", "字字字〜字"), [2.0, 3.0]);
}

#[test]
fn ideographs_have_a_space_next_to_letters_and_digits() {
    // the space is an eighth of the 20px wide characters
    assert_eq!(lines("autospace_default", "width: max-content", "中1中1中1中1中"), [(0.0, 200.0)]);
    // (from here on 2px, which are whole pixels)
    let widths = |name: &str, style: &str, body: &str| lines(&format!("autospace_{name}"), &format!("text-autospace-size: 0.1; {style}"), body).iter().map(|line| line.1).collect::<Vec<_>>();
    let max = "width: max-content";
    let one = |name: &str, body: &str| widths(name, max, body);
    let styled = |name: &str, style: &str, body: &str| widths(name, &format!("{max}; {style}"), body);
    assert_eq!(one("both", "中xx中"), [84.0]);
    assert_eq!(one("digit", "中1"), [42.0]);
    assert_eq!(one("space", "中 x"), [60.0]);
    assert_eq!(one("wbr", "中<wbr>x"), [40.0]);
    assert_eq!(one("br", "中<br>x"), [20.0, 20.0]);
    // (the last line is the one around the box)
    assert_eq!(one("box", "中<span style='display: inline-block'>x</span>中"), [20.0, 60.0]);
    // the values
    assert_eq!(styled("none", "text-autospace: no-autospace", "中x1中"), [80.0]);
    assert_eq!(styled("alpha", "text-autospace: ideograph-alpha", "中x1中"), [82.0]);
    assert_eq!(styled("numeric", "text-autospace: ideograph-numeric insert", "x中1"), [62.0]);
    assert_eq!(styled("insert", "text-autospace: no-autospace; text-autospace: insert", "中x"), [42.0]);
    // (what is not supported is ignored, as is a size below 0)
    assert_eq!(styled("replace", "text-autospace: no-autospace; text-autospace: replace", "中x"), [40.0]);
    assert_eq!(styled("size", "text-autospace-size: 0.25; text-autospace-size: -1", "中x"), [45.0]);
    // letter spacing is added to it
    assert_eq!(styled("letter", "letter-spacing: 10px", "中x"), [52.0]);
    // preformatted text has none
    assert_eq!(one("code", "<code style='font: inherit'>中x</code>"), [40.0]);

    // a line that breaks there does not have it
    assert_eq!(widths("break_behind", "width: 40px", "中中xx"), [40.0, 40.0]);
    assert_eq!(widths("break_before", "width: 40px", "xx中中"), [40.0, 40.0]);
    assert_eq!(widths("fits", "width: 62px", "中中x中"), [62.0, 20.0]);
    assert_eq!(widths("fits_not", "width: 61px", "中中x中"), [40.0, 42.0]);
    assert_eq!(widths("min", "width: min-content", "中xx中"), [20.0, 40.0, 20.0]);
    assert_eq!(widths("break_spans", "width: 40px", "<b>中中</b><i>xx</i>"), [40.0, 40.0]);
    assert_eq!(widths("break_emergency", "width: 50px; line-break: anywhere", "中xx中"), [42.0, 42.0]);
    let pre_wrap = "width: 45px; white-space: pre-wrap";
    assert_eq!(widths("pre_wrap", pre_wrap, "中x\nx中\n中中x"), [42.0, 42.0, 40.0, 20.0]);
    // a hyphen behind a space in the same word
    assert_eq!(widths("hyphen", "width: 100px; hyphenate-character: '-'", "中xx&shy;xxx中"), [82.0, 82.0]);

    // the line ends where its text does
    let right = lines("autospace_right", "text-autospace-size: 0.1; width: 50px; text-align: right", "中中x中");
    assert_eq!(right, [(10.0, 40.0), (8.0, 42.0)]);
}

#[test]
fn font_relative_units_use_the_fonts_of_the_document() {
    // (the `0` of the one font has no width, and the ideograph of the other is half an em wide)
    let resources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt/css/css-values/resources");
    for font in ["ChTestZeroWidthZero.woff", "IcTestHalfWidth.woff2", "ExTest.woff"] {
        std::fs::copy(resources.join(font), crate::common::tmp_dir(module_path!()).join(format!("units_{font}"))).unwrap();
    }
    let width = |name: &str, families: &str, value: &str| {
        let html = format!(
            "<!DOCTYPE html><style>@font-face {{ font-family: Zero; src: url(units_ChTestZeroWidthZero.woff) }} \
             @font-face {{ font-family: Half; src: url(units_IcTestHalfWidth.woff2) }} \
             @font-face {{ font-family: Ex; src: url(units_ExTest.woff) }} \
             p {{ font: 80px {families}; width: {value} }}</style><p id=p></p>"
        );
        measure(&dump(&format!("units_{name}"), &html), "p", "width").round()
    };
    assert_eq!(width("ch", "Zero", "calc(100px + 5ch)"), 100.0);
    assert_eq!(width("ex", "Ex", "10ex"), 100.0);
    assert_eq!(width("ic", "Half", "2ic"), 80.0);
    // the first font of the list that has the character
    assert_eq!(width("ch_second", "Half, Zero", "calc(100px + 5ch)"), 100.0);
    assert_eq!(width("ic_second", "Zero, Half", "2ic"), 80.0);
    // the declaration of the font can be behind the length, and only the last one counts
    assert_eq!(width("behind", "serif", "calc(100px + 5ch); font-family: Zero"), 100.0);
    assert_eq!(width("behind_important", "serif", "calc(100px + 5ch); font: 80px Zero !important; font: 80px Half"), 100.0);
    // no font of the list has it
    assert_eq!(width("ch_none", "Half", "2ch"), 80.0);
    assert_eq!(width("ic_none", "Zero", "1ic"), 80.0);
}

#[test]
fn upright_letters_have_no_space_next_to_ideographs() {
    // (the length of a vertical line is its height)
    let length = |name: &str, style: &str| {
        let body = format!("<p id=p style='margin: 0; font: 20px/20px A; text-autospace-size: 0.1; {style}'>中xx中</p>");
        let font = format!("autospace_{name}.ttf");
        let ahem = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt/fonts/Ahem.ttf");
        std::fs::copy(ahem, crate::common::tmp_dir(module_path!()).join(&font)).unwrap();
        let html = format!("<!DOCTYPE html><style>@font-face {{ font-family: A; src: url({font}) }}</style>{body}");
        measure(&dump(&format!("autospace_{name}"), &html), "p", "height").round()
    };
    assert_eq!(length("vertical", "writing-mode: vertical-rl"), 84.0);
    assert_eq!(length("upright", "writing-mode: vertical-rl; text-orientation: upright"), 80.0);
    // `text-orientation` has no effect in the sideways modes
    assert_eq!(length("sideways_rl", "writing-mode: sideways-rl; text-orientation: upright"), 84.0);
    assert_eq!(length("sideways_lr", "writing-mode: sideways-lr; text-orientation: upright"), 84.0);
}

#[test]
fn the_innermost_common_element_has_the_space_next_to_ideographs() {
    let width = |name: &str, body: &str| lines(&format!("autospace_{name}"), "text-autospace-size: 0.1; width: max-content", body)[0].1;
    // the one of the paragraph is 2px wide
    assert_eq!(width("span", "中<b>x</b>中"), 64.0);
    assert_eq!(width("off_inside", "中<b style='text-autospace: no-autospace'>x中</b>"), 62.0);
    assert_eq!(width("off_outside", "<b style='text-autospace: no-autospace'>中<i style='text-autospace: normal'>x中</i></b>"), 62.0);
    assert_eq!(width("siblings", "<b style='text-autospace-size: 1'>中</b><b style='text-autospace-size: 2'>x</b>"), 42.0);
    // (20 and 40px wide characters)
    assert_eq!(width("larger", "中<b style='font-size: 40px'>x中</b>"), 106.0);
    // a margin or padding is in between, and an empty element is not
    assert_eq!(width("padding", "中<b style='padding-left: 10px'>x</b>"), 50.0);
    assert_eq!(width("empty", "中<b></b>x"), 42.0);
    assert_eq!(width("isolate", "中<bdi>x</bdi>"), 42.0);
}

#[test]
fn chinese_quotation_marks_start_and_end_lines() {
    let widths = |name: &str, body: &str| lines(name, "width: 60px", body).iter().map(|line| line.1 / 20.0).collect::<Vec<_>>();
    assert_eq!(widths("quotes_closing", "中中”中中"), [3.0, 2.0]);
    assert_eq!(widths("quotes_opening", "中中中“中"), [3.0, 2.0]);
    // also where an element starts or ends next to the mark
    assert_eq!(widths("quotes_opening_span", "中中中“<b>中</b>”"), [3.0, 3.0]);
    assert_eq!(widths("quotes_closing_span", "中<b>中</b>”中中"), [3.0, 2.0]);
    assert_eq!(widths("quotes_in_spans", "中<b>中”</b>中中"), [3.0, 2.0]);
    // but not in Latin text
    assert_eq!(widths("quotes_latin", "xx”xx"), [5.0]);
}
