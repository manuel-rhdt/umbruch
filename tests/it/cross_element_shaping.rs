//! Text in different elements that is set the same way is shaped as one text: kerned and joined
//! across the boundary of the elements (CSS Text 3, "Shaping Across Element Boundaries"), and
//! the punctuation of `text-spacing-trim` is collapsed across it.

use crate::common;

use serde_json::Value;

fn dump(name: &str, body: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!()).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/fonts/HaltTest.ttf"),
        dir.join("HaltTest.ttf"),
    )
    .unwrap();
    let input = dir.join("input.html");
    std::fs::write(
        &input,
        format!(
            "<style>@font-face {{ font-family: H; src: url(HaltTest.ttf) }} \
             @page {{ size: 400px 300px; margin: 20px }} body {{ margin: 0; font: 40px/50px \"TeX Gyre Heros\" }} \
             p {{ margin: 0 }} .h {{ font-family: H }}</style>{body}"
        ),
    )
    .unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join("output.pdf"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The `kerned` items of paragraph number `paragraph` as text: glyphs in brackets and the
/// adjustments between them.
fn items(dump: &Value, paragraph: usize) -> String {
    dump["paint"]["text"][paragraph]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "kerned")
        .map(|op| op["items"].to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The adjustments (not the glyphs) of the paragraph.
fn adjustments(dump: &Value, paragraph: usize) -> Vec<f64> {
    dump["paint"]["text"][paragraph]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "kerned")
        .flat_map(|op| op["items"].as_array().unwrap())
        .filter_map(|item| item.as_f64())
        .collect()
}

#[test]
fn a_kern_pair_is_kerned_across_the_boundary_of_two_elements() {
    let dump = dump("kern", "<p>AV</p><p>A<span>V</span></p><p>A<b style=\"font-weight: normal\">V</b></p>");
    assert_eq!(adjustments(&dump, 0), [75.0]);
    // the same kern, and the same glyphs: A is narrower by it
    assert_eq!(adjustments(&dump, 1), [75.0]);
    assert_eq!(adjustments(&dump, 2), [75.0]);
}

#[test]
fn text_that_is_set_differently_is_not_kerned_across_the_boundary() {
    // another size, another font: the text does not shape together
    let dump = dump(
        "differently",
        "<p>A<span style=\"font-size: 41px\">V</span></p><p>A<span style=\"font-family: 'TeX Gyre Cursor'\">V</span></p>",
    );
    assert!(adjustments(&dump, 0).is_empty(), "{}", items(&dump, 0));
    assert!(adjustments(&dump, 1).is_empty(), "{}", items(&dump, 1));
}

#[test]
fn a_change_of_color_does_not_stop_the_kerning() {
    let dump = dump("color", "<p>A<span style=\"color: red\">V</span></p>");
    assert_eq!(adjustments(&dump, 0), [75.0]);
}

#[test]
fn arabic_letters_join_across_the_boundary_of_two_elements() {
    let dump = dump(
        "arabic",
        "<style>p { font-family: 'DejaVu Sans' }</style><p dir=\"rtl\">بيت</p><p dir=\"rtl\">ب<span>ي</span>ت</p>\
         <p dir=\"rtl\">ب<span style=\"font-size: 41px\">ي</span>ت</p>",
    );
    let glyphs = |paragraph: usize| -> Vec<u64> {
        dump["paint"]["text"][paragraph]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["op"] == "kerned")
            .flat_map(|op| op["items"].as_array().unwrap().iter().flat_map(|item| item.as_array().cloned().unwrap_or_default()))
            .map(|glyph| glyph.as_u64().unwrap())
            .collect()
    };
    let whole = glyphs(0);
    assert_eq!(whole.len(), 3);
    // the same forms (initial, medial, final), in the order that the lines of text are drawn
    let mut split = glyphs(1);
    split.sort();
    let mut expected = whole.clone();
    expected.sort();
    assert_eq!(split, expected);
    // another size does not shape together: the letters are in their isolated forms
    let mut apart = glyphs(2);
    apart.sort();
    assert_ne!(apart, expected);
}

/// The glyphs of paragraph number `paragraph`.
fn glyph_count(dump: &Value, paragraph: usize) -> usize {
    dump["paint"]["text"][paragraph]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "kerned")
        .flat_map(|op| op["items"].as_array().unwrap().iter().flat_map(|item| item.as_array().cloned().unwrap_or_default()))
        .count()
}

#[test]
fn a_ligature_across_the_boundary_is_not_formed_and_nothing_is_lost() {
    let dump = dump("ligature", "<p>fi</p><p>f<span>i</span></p>");
    assert_eq!(glyph_count(&dump, 0), 1);
    assert_eq!(glyph_count(&dump, 1), 2);
}

#[test]
fn a_ligature_across_the_boundary_does_not_stop_the_kerning_or_the_other_ligatures() {
    // `AV` is kerned, `fi` is across the boundary and not formed, `fl` is inside of the element
    // and formed: the text is not shaped run by run because of the `fi`
    let dump = dump("ligature_rest", "<p>AVf<span>i</span> <span>fl</span></p><p>x<span>fi</span></p>");
    assert_eq!(adjustments(&dump, 0), [75.0]);
    // A V f i, a space, fl
    assert_eq!(glyph_count(&dump, 0), 6);
    // the ligature that is in the element is formed: x and fi
    assert_eq!(glyph_count(&dump, 1), 2);
}

#[test]
fn adjacent_punctuation_collapses_across_the_boundary_of_two_elements() {
    // `」` in front of `。` is trimmed (500 of a 1000 em), also if the stop is in an element
    let whole = dump("trim_whole", "<p class=\"h\">あ」。い</p><p class=\"h\">あ」<span>。い</span></p>");
    assert_eq!(adjustments(&whole, 0), [500.0]);
    assert_eq!(adjustments(&whole, 1), [500.0]);
}

/// The glyphs of the lines of paragraph number `paragraph`, sorted: the forms of the letters,
/// whatever the order that they are drawn in.
fn sorted_glyphs(dump: &Value, paragraph: usize) -> Vec<u64> {
    let mut glyphs: Vec<u64> = dump["paint"]["text"][paragraph]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "kerned")
        .flat_map(|op| op["items"].as_array().unwrap().iter().flat_map(|item| item.as_array().cloned().unwrap_or_default()))
        .map(|glyph| glyph.as_u64().unwrap())
        .collect();
    glyphs.sort();
    glyphs
}

fn line_count(dump: &Value, paragraph: usize) -> usize {
    let ops = dump["paint"]["text"][paragraph]["ops"].as_array().unwrap();
    ops.iter().filter(|op| op["op"] == "kerned").count()
}

#[test]
fn arabic_letters_keep_their_forms_where_a_line_breaks_inside_of_a_word() {
    let dump = dump(
        "arabic_break",
        "<style>p { font-family: 'DejaVu Sans' } .n { width: 60px }</style>\
         <p dir=rtl>بيتبيت</p>\
         <p dir=rtl class=n style='overflow-wrap: anywhere'>بيتبيت</p>\
         <p dir=rtl class=n style='word-break: break-all'>بيتبيت</p>\
         <p dir=rtl class=n style='overflow-wrap: anywhere; white-space: pre-wrap'>بيتبيت</p>\
         <p dir=rtl class=n style='overflow-wrap: anywhere'>ب<span style='color: red'>يتب</span>يت</p>",
    );
    let whole = sorted_glyphs(&dump, 0);
    assert_eq!((whole.len(), line_count(&dump, 0)), (6, 1));
    for paragraph in 1..5 {
        assert!(line_count(&dump, paragraph) > 1, "paragraph {paragraph} is on one line");
        assert_eq!(sorted_glyphs(&dump, paragraph), whole, "paragraph {paragraph}");
    }
}

#[test]
fn arabic_letters_keep_their_forms_in_front_of_a_hyphen() {
    let dump = dump(
        "arabic_hyphen",
        "<style>p { font-family: 'DejaVu Sans' }</style><p dir=rtl>بيتبيت</p><p dir=rtl>\u{2010}</p>\
         <p dir=rtl style='width: 80px'>بيت&shy;بيت</p>",
    );
    let mut expected = sorted_glyphs(&dump, 0);
    expected.extend(sorted_glyphs(&dump, 1));
    expected.sort();
    assert_eq!(sorted_glyphs(&dump, 2), expected);
}
