//! Simple MathML tests, expressed against the layout dump.

use crate::common;

use formel::{
    host::{Fragment, NodeLayout, Point},
    shaper::Shaper,
    standalone::{MathDocument, NodeId, StyleOptions},
};
use serde_json::Value;
use std::collections::HashMap;

fn dump(name: &str, html: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{}.html", name));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("mathml__{}.pdf", name)))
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

fn height(dump: &Value, id: &str) -> f64 {
    find(&dump["document"], id).unwrap_or_else(|| panic!("no element with id {}", id))["border_box"]
        ["height"]
        .as_f64()
        .unwrap()
}

fn fonts(dump: &Value) -> Vec<String> {
    let mut names = Vec::new();
    for run in dump["paint"]["text"].as_array().unwrap() {
        for op in run["ops"].as_array().unwrap() {
            if op["op"] == "font" {
                names.push(op["name"].as_str().unwrap().to_string());
            }
        }
    }
    names
}

#[test]
fn math_elements_are_kept_in_the_tree() {
    let dump = dump(
        "tree",
        r#"<p id="p"><math id="m"><mi>x</mi><mo>+</mo><mn id="n">1</mn></math></p>"#,
    );
    let math = find(&dump["document"], "m").unwrap();
    assert_eq!(math["tag"], "math");
    let tags: Vec<&str> = math["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["tag"].as_str().unwrap())
        .collect();
    assert_eq!(tags, ["mi", "mo", "mn"]);
    assert_eq!(find(&dump["document"], "n").unwrap()["tag"], "mn");
}

#[test]
fn inline_math_does_not_break_the_line() {
    let dump = dump(
        "inline",
        r#"<style>body { margin: 0 }</style>
           <p id="with" style="margin: 0">a <math><mi>x</mi><mo>+</mo><mn>1</mn></math> b</p>
           <p id="without" style="margin: 0">a x + 1 b</p>"#,
    );
    assert_eq!(height(&dump, "with"), height(&dump, "without"));
}

#[test]
fn math_text_uses_a_math_font() {
    let dump = dump(
        "font",
        r#"<p>a <math><mi>x</mi><mo>+</mo><mn>1</mn></math> b</p>"#,
    );
    let fonts = fonts(&dump);
    assert!(
        fonts.iter().any(|f| f.contains("Math")),
        "no math font in {:?}",
        fonts
    );
    assert!(
        fonts.iter().any(|f| !f.contains("Math")),
        "surrounding text should keep its font: {:?}",
        fonts
    );
}

#[test]
fn text_after_math_flows_on() {
    let dump = dump(
        "flow",
        r#"<style>body { margin: 0 }</style>
           <p id="p" style="margin: 0"><math><mi>x</mi></math></p><div id="d">after</div>"#,
    );
    let y = |id: &str| {
        find(&dump["document"], id).unwrap()["border_box"]["y"]
            .as_f64()
            .unwrap()
    };
    assert!(y("d") >= y("p") + height(&dump, "p") - 0.001);
}

/// The x positions of the glyphs of the math font, in drawing order.
fn math_glyph_xs(dump: &Value) -> Vec<f64> {
    let mut xs = Vec::new();
    for run in dump["paint"]["text"].as_array().unwrap() {
        for op in run["ops"].as_array().unwrap() {
            if op["op"] == "transform" {
                xs.push(op["matrix"][4].as_f64().unwrap());
            }
        }
    }
    xs
}

fn gap_between_a_and_b(name: &str, width: &str) -> f64 {
    let dump = dump(
        name,
        &format!(
            r#"<style>body {{ margin: 0 }}</style>
               <p style="margin: 0"><math><mi>a</mi><mspace width="{}"/><mi>b</mi></math></p>"#,
            width
        ),
    );
    let xs = math_glyph_xs(&dump);
    assert_eq!(xs.len(), 2, "expected exactly two glyphs: {:?}", xs);
    xs[1] - xs[0]
}

#[test]
fn mspace_adds_horizontal_space() {
    let none = gap_between_a_and_b("mspace_none", "0");
    let px = gap_between_a_and_b("mspace_px", "48px");
    assert!(
        (px - none - 48.0).abs() < 0.01,
        "none: {}, 48px: {}",
        none,
        px
    );
}

#[test]
fn mspace_supports_em_and_named_spaces() {
    let none = gap_between_a_and_b("mspace_none2", "0");
    // the font size is 16px
    let em = gap_between_a_and_b("mspace_em", "2em");
    assert!(
        (em - none - 32.0).abs() < 0.01,
        "none: {}, 2em: {}",
        none,
        em
    );
    let named = gap_between_a_and_b("mspace_named", "thickmathspace");
    assert!(
        (named - none - 16.0 * 5.0 / 18.0).abs() < 0.05,
        "none: {}, thick: {}",
        none,
        named
    );
}

#[test]
fn mspace_with_negative_width_moves_back() {
    let none = gap_between_a_and_b("mspace_none3", "0");
    let negative = gap_between_a_and_b("mspace_negative", "-8px");
    assert!(
        (none - negative - 8.0).abs() < 0.01,
        "none: {}, -8px: {}",
        none,
        negative
    );
}

/// The glyph ids of the `TJ` operators of the text, in order (the numbers between them are kerns).
fn glyph_ids(dump: &Value) -> Vec<u64> {
    let mut ids = Vec::new();
    for run in dump["paint"]["text"].as_array().unwrap() {
        for op in run["ops"].as_array().unwrap() {
            if op["op"] == "kerned" {
                for item in op["items"].as_array().unwrap() {
                    if let Some(glyphs) = item.as_array() {
                        ids.extend(glyphs.iter().map(|g| g.as_u64().unwrap()));
                    }
                }
            }
        }
    }
    ids
}

fn glyph_count_in_math_font(dump: &Value) -> usize {
    glyph_ids(dump).len()
}

#[derive(Debug)]
struct PositionedGlyph {
    id: u64,
    x: f64,
    y: f64,
    size: f64,
}

fn collect_formel_glyphs(
    doc: &MathDocument,
    layouts: &HashMap<NodeId, NodeLayout>,
    node: NodeId,
    parent: Point,
    out: &mut Vec<PositionedGlyph>,
) {
    let Some(layout) = layouts.get(&node) else {
        return;
    };
    let position = parent + layout.location;
    for fragment in &layout.fragments {
        if let Fragment::Glyphs { origin, font_size, glyphs } = fragment {
            let run = position + *origin;
            out.extend(glyphs.iter().map(|glyph| {
                let point = run + glyph.offset;
                PositionedGlyph {
                    id: u64::from(glyph.glyph),
                    x: f64::from(point.x),
                    y: f64::from(point.y),
                    size: f64::from(*font_size),
                }
            }));
        }
    }
    for &child in &doc.node(node).children {
        collect_formel_glyphs(doc, layouts, child, position, out);
    }
}

/// Latin Modern Math as a font file, decoded from the WOFF2 file that is built into Umbruch.
fn latin_modern_math() -> &'static [u8] {
    static FONT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        wuff::decompress_woff2(include_bytes!("../../resources/fonts/bundled/latinmodern-math-0.woff2"))
            .expect("the built-in font is a valid WOFF2 file")
    })
}

#[test]
fn glyph_spacing_matches_formel() {
    let font = Shaper::from_static(latin_modern_math(), 0).unwrap();
    let cases = [
        ("operators", "
            <mi>sin</mi><mo>(</mo><mi>x</mi><mo>)</mo><mo>+</mo><mn>2</mn><mo>=</mo><mn>4</mn>"),
        ("fraction_radical", "
            <mo>(</mo><mfrac><mi>f</mi><msqrt><mi>x</mi><mo>+</mo><mn>1</mn></msqrt></mfrac><mo>)</mo>"),
        ("nested_scripts", "
            <msubsup><mi>f</mi><mi>i</mi><msup><mi>x</mi><mn>2</mn></msup></msubsup><mi>y</mi>"),
        ("accents", r#"
            <mover><msup><mi>x</mi><mn>2</mn></msup><mrow><mo>^</mo></mrow></mover>
            <mo>+</mo><mi mathvariant="bold">&#x131;</mi>"#),
        ("limits", r#"
            <mstyle displaystyle="true">
                <munderover><mo>∑</mo><mi>i</mi><mi>n</mi></munderover><mi>x</mi>
            </mstyle>"#),
        ("matrix", "
            <mo>[</mo><mtable>
                <mtr><mtd><mi>x</mi></mtd><mtd><mn>10</mn></mtd></mtr>
                <mtr><mtd><mn>2</mn></mtd><mtd><mi>y</mi></mtd></mtr>
            </mtable><mo>]</mo>"),
        ("matrix_interior", r#"
            <mo>(</mo><mtable displaystyle="true" rowspacing="0.25em 0.5em" columnspacing="1em 1.5em">
                <mtr><mtd><mn>1</mn></mtd><mtd><mn>23</mn></mtd><mtd><mi>x</mi></mtd></mtr>
                <mtr><mtd><mfrac><mn>1</mn><mn>2</mn></mfrac></mtd><mtd/><mtd><mn>4</mn></mtd></mtr>
                <mtr><mtd><mn>56</mn></mtd><mtd><mi>y</mi></mtd><mtd><mn>7</mn></mtd></mtr>
            </mtable><mo>)</mo>"#),
        ("matrix_custom_spacing", r#"
            <mtable frame="solid" framespacing="0.5em 0.25em" style="line-height: 1.44">
                <mtr>
                    <mtd style="padding: 1px 3px 2px 4px"><mn>1</mn></mtd>
                    <mtd><mspace width="0" height="0.84em" depth="0.36em"/><mn>2</mn></mtd>
                </mtr>
                <mtr style="line-height: 0">
                    <mtd><mn>3</mn></mtd><mtd style="padding: 0"><mn>4</mn></mtd>
                </mtr>
            </mtable>"#),
        ("matrix_spans", r#"
            <mtable rowspacing="0.6ex" columnspacing="1em 2em">
                <mlabeledtr>
                    <mtd><mtext>(i)</mtext></mtd>
                    <mtd rowspan="2"><mn>1</mn></mtd>
                    <mtd><mn>2</mn></mtd><mtd><mn>3</mn></mtd>
                </mlabeledtr>
                <mtr><mtd columnspan="2"><mn>456</mn></mtd></mtr>
                <mtr><mtd><mn>7</mn></mtd><mtd><mn>8</mn></mtd><mtd><mn>9</mn></mtd></mtr>
            </mtable>"#),
        ("matrix_percentage_line_height", r#"
            <mtable style="line-height: 150%">
                <mtr><mtd style="font-size: 20px"><mn>1</mn></mtd></mtr>
                <mtr><mtd><mn>2</mn></mtd></mtr>
            </mtable>"#),
    ];
    for (name, body) in cases {
        let markup = format!(r#"<math id="m" display="inline">{body}</math>"#);
        let doc = formel::mathmlparser::parse(markup.as_bytes()).unwrap();
        let oracle = formel::layout(&doc, &font, StyleOptions::default());
        let root = doc.root().unwrap();
        let mut expected = Vec::new();
        collect_formel_glyphs(&doc, &oracle.layouts, root, Point::default(), &mut expected);

        let actual = dump(&format!("oracle_{name}"), &format!(
            r#"<style>
                p {{ line-height: 2 }}
                math {{ font-family: "Latin Modern Math"; font-size: 16px }}
            </style><p>{markup}</p>"#,
        ));
        let ids = glyph_ids(&actual);
        assert_eq!(ids.len(), expected.len(), "{name}: glyph count");
        let [left, top, width, height] = box_of(&actual, "m");
        // A position combines the snapped node and glyph offsets, while sizes are snapped once.
        let close = |what: &str, actual: f64, expected: f64, subpixels: f64| {
            assert!((actual - expected).abs() < subpixels / 16.0 + 0.002, "{name}: {what}: {actual} != {expected}");
        };
        let oracle_root = &oracle.layouts[&root];
        close("formula width", width, f64::from(oracle_root.size.width), 1.0);
        close("formula height", height, f64::from(oracle_root.size.height), 1.0);
        let mut positions = Vec::new();
        for run in actual["paint"]["text"].as_array().unwrap() {
            let mut size = None;
            for op in run["ops"].as_array().unwrap() {
                match op["op"].as_str() {
                    Some("font") => {
                        assert_eq!(op["name"], "LatinModernMath-Regular", "{name}");
                        size = op["size"].as_f64();
                    }
                    Some("transform") => positions.push((
                        op["matrix"][4].as_f64().unwrap() - left,
                        op["matrix"][5].as_f64().unwrap() - top,
                        size.unwrap(),
                    )),
                    _ => {}
                }
            }
        }
        assert_eq!(positions.len(), ids.len(), "{name}: glyph transforms");
        for (index, ((id, (x, y, size)), reference)) in
            ids.into_iter().zip(positions).zip(expected).enumerate()
        {
            assert_eq!(id, reference.id, "{name}: glyph {index}");
            close(&format!("glyph {index} x"), x, reference.x, 2.0);
            close(&format!("glyph {index} y"), y, reference.y, 2.0);
            close(&format!("glyph {index} size"), size, reference.size, 1.0);
        }
    }
}

#[test]
fn multi_letter_identifiers_are_upright_unless_a_variant_is_given() {
    // the glyph ids of the same letters in italic and in normal style differ
    let glyphs = |name: &str, math: &str| {
        glyph_ids(&dump(name, &format!("<p><math>{}</math></p>", math)))
    };
    let multi = glyphs("mi_multi", "<mi>sin</mi>");
    let upright = glyphs("mi_multi_normal", r#"<mi mathvariant="normal">sin</mi>"#);
    let italic = glyphs("mi_multi_italic", r#"<mi mathvariant="italic">sin</mi>"#);
    assert_eq!(multi, upright);
    assert_ne!(multi, italic);

    let single = glyphs("mi_single", "<mi>x</mi>");
    let single_italic = glyphs("mi_single_italic", r#"<mi mathvariant="italic">x</mi>"#);
    let single_normal = glyphs("mi_single_normal", r#"<mi mathvariant="normal">x</mi>"#);
    assert_eq!(single, single_italic);
    assert_ne!(single, single_normal);
    assert_eq!(
        glyph_count_in_math_font(&dump("mi_count", "<math><mi>sin</mi></math>")),
        3
    );
}

#[test]
fn fractions_have_tex_like_space_on_both_sides() {
    let dump = formula("mfrac_space", r#"<mfrac id="f"><mn>1</mn><mn>2</mn></mfrac>"#);
    let [x, _, width, _] = box_of(&dump, "f");
    let rule = &dump["paint"]["lines"][0];
    let left = rule["from"][0].as_f64().unwrap() - x;
    let right = x + width - rule["to"][0].as_f64().unwrap();
    // Formel already adds 0.12em of TeX delimiter space.
    for gap in [left, right] {
        assert!((gap - 0.12 * 16.0).abs() < 0.05, "{gap}");
    }
}

#[test]
fn math_root_padding_is_applied_once() {
    let plain = dump("math_root_plain", r#"<math id="m"><mi>x</mi></math>"#);
    let padded = dump("math_root_padded", r#"<math id="m" style="padding: 4px"><mi>x</mi></math>"#);
    let [_, _, plain_width, plain_height] = box_of(&plain, "m");
    let [_, _, padded_width, padded_height] = box_of(&padded, "m");
    assert!((padded_width - plain_width - 8.0).abs() < 0.01);
    assert!((padded_height - plain_height - 8.0).abs() < 0.01);
}

fn math_height(name: &str, math: &str) -> f64 {
    let dump = dump(
        name,
        &format!(
            r#"<style>body {{ margin: 0 }}</style><p style="margin: 0"><math id="m" display="inline">{}</math></p>"#,
            math
        ),
    );
    height(&dump, "m")
}

fn math_width(name: &str, math: &str) -> f64 {
    let dump = dump(
        name,
        &format!(r#"<style>body {{ margin: 0 }}</style><p style="margin: 0"><math id="m" display="inline">{}</math></p>"#, math),
    );
    find(&dump["document"], "m").unwrap()["border_box"]["width"].as_f64().unwrap()
}

#[test]
fn displaystyle_attribute_selects_the_display_style() {
    // a large operator is only large in display style
    let sum = |attr: &str| format!(r#"<mstyle {}><mo>∑</mo></mstyle>"#, attr);
    let inline = math_height("ds_default", &sum(""));
    let display = math_height("ds_true", &sum(r#"displaystyle="true""#));
    let off = math_height("ds_false", &sum(r#"displaystyle="false""#));
    assert!(display > inline + 1.0, "display: {}, inline: {}", display, inline);
    assert!((off - inline).abs() < 0.01, "off: {}, inline: {}", off, inline);
}

#[test]
fn scriptlevel_attribute_sets_the_script_level() {
    let width = |name: &str, attr: &str| {
        math_width(name, &format!(r#"<mstyle {}><mi>x</mi><mi>x</mi></mstyle>"#, attr))
    };
    let base = width("sl_none", "");
    let one = width("sl_one", r#"scriptlevel="1""#);
    let plus = width("sl_plus", r#"scriptlevel="+1""#);
    let zero = width("sl_zero", r#"scriptlevel="0""#);
    assert!(one < base - 1.0, "one: {}, base: {}", one, base);
    assert!((plus - one).abs() < 0.01, "plus: {}, one: {}", plus, one);
    assert!((zero - base).abs() < 0.01, "zero: {}, base: {}", zero, base);
    // an invalid value is ignored
    assert!((width("sl_bad", r#"scriptlevel="big""#) - base).abs() < 0.01);
}

#[test]
fn mathsize_attribute_sets_the_font_size() {
    let width = |name: &str, attr: &str| {
        math_width(name, &format!(r#"<mstyle {}><mi>x</mi></mstyle>"#, attr))
    };
    let base = width("ms_none", "");
    let double = width("ms_200", r#"mathsize="200%""#);
    let em = width("ms_em", r#"mathsize="2em""#);
    assert!((double / base - 2.0).abs() < 0.02, "double: {}, base: {}", double, base);
    assert!((em - double).abs() < 0.01, "em: {}, double: {}", em, double);
    assert!((width("ms_bad", r#"mathsize="huge""#) - base).abs() < 0.01);
}

#[test]
fn table_math_style_controls_cell_contents() {
    let fraction_height = |name: &str, display: &str, table_attrs: &str| {
        let dump = dump(name, &format!(
            r#"<math display="{display}"><mtable {table_attrs}><mtr><mtd>
                <mfrac id="fraction"><mi>x</mi><mi>y</mi></mfrac>
            </mtd></mtr></mtable></math>"#,
        ));
        height(&dump, "fraction")
    };
    let compact = fraction_height("table_inline", "inline", "");
    let display = fraction_height("table_display", "inline", r#"displaystyle="TRUE""#);
    assert!(display > compact + 1.0, "display: {display}, compact: {compact}");

    for (name, root, attrs, expected) in [
        ("table_block_default", "block", "", compact),
        ("table_block_display", "block", r#"displaystyle="true""#, display),
        ("table_block_compact", "block", r#"displaystyle="false""#, compact),
        ("table_author_compact", "inline", r#"displaystyle="true" style="math-style: compact""#, compact),
    ] {
        let actual = fraction_height(name, root, attrs);
        assert!((actual - expected).abs() < 0.01, "{name}: {actual} != {expected}");
    }
}

#[test]
fn table_trims_cell_padding_at_the_perimeter() {
    let dump = formula("table_spacing", r#"
        <mtable id="t"><mtr id="row">
          <mtd id="first"><mi id="a">x</mi></mtd>
          <mtd id="last"><mi id="b">x</mi></mtd>
        </mtr></mtable>"#);
    let [left, _, width, _] = box_of(&dump, "t");
    let [first, _, first_width, _] = box_of(&dump, "first");
    let [last, _, last_width, _] = box_of(&dump, "last");
    let [a, _, a_width, _] = box_of(&dump, "a");
    let [b, _, b_width, _] = box_of(&dump, "b");
    // a cell includes the italic correction of its trailing glyph
    let single = formula("table_spacing_single", r#"<mi id="a">x</mi>"#);
    let [_, _, math_width, _] = box_of(&single, "m");
    let [_, _, single_width, _] = box_of(&single, "a");
    let italic_correction = math_width - single_width;
    assert!(italic_correction > 0.0, "{italic_correction}");
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1.0 / 16.0 + 0.002, "{a} != {b}");
    close(a, left);
    close(b + b_width + italic_correction, left + width);
    close(b - (a + a_width), 16.0 + italic_correction);
    close(first, left);
    close(first + first_width, last);
    close(last + last_width, left + width);
    close(height(&dump, "row"), 1.2 * 16.0);
}

#[test]
fn annotation_xml_is_not_rendered() {
    // an HTML integration point: its content is parsed as HTML, but it is annotation, not content
    let dump = dump(
        "annotation_xml",
        r#"<style>body { margin: 0 }</style>
           <p style="margin: 0"><math><semantics><mi>x</mi><annotation-xml encoding="text/html"><img id="a" width="20" height="20" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='20' height='20'%3E%3Crect width='20' height='20'/%3E%3C/svg%3E"></annotation-xml></semantics></math></p>"#,
    );
    let img = find(&dump["document"], "a");
    assert!(
        img.map_or(true, |img| img["border_box"].is_null()),
        "the image in annotation-xml was laid out: {:?}",
        img
    );
}

const RED_40X30: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='40' height='30'%3E%3Crect width='40' height='30' fill='%23c33'/%3E%3C/svg%3E";

fn box_of(dump: &Value, id: &str) -> [f64; 4] {
    let b = &find(&dump["document"], id).unwrap_or_else(|| panic!("no element with id {}", id))["border_box"];
    ["x", "y", "width", "height"].map(|key| b[key].as_f64().unwrap())
}

fn formula(name: &str, math: &str) -> Value {
    dump(
        name,
        &format!(
            r#"<style>body {{ margin: 0 }}</style><p style="margin: 0"><math id="m" display="inline">{}</math></p>"#,
            math
        ),
    )
}

#[test]
fn an_image_in_mtext_is_laid_out_in_the_formula() {
    let without = formula("img_none", "<mi>x</mi><mtext></mtext><mi>y</mi>");
    let with = formula(
        "img_mtext",
        &format!(r#"<mi>x</mi><mtext><img id="i" src="{}"></mtext><mi>y</mi>"#, RED_40X30),
    );
    let [_, _, width_without, _] = box_of(&without, "m");
    let [math_x, math_y, width, height] = box_of(&with, "m");
    let [x, y, image_width, image_height] = box_of(&with, "i");
    // the formula is as wide as the image makes it, and as high
    assert!((width - width_without - 40.0).abs() < 0.01, "{} {}", width, width_without);
    assert!(height >= 30.0 - 0.01, "height: {}", height);
    assert!((image_width - 40.0).abs() < 0.01 && (image_height - 30.0).abs() < 0.01);
    // the image is inside of the formula, between x and y
    assert!(x > math_x && x + image_width < math_x + width, "x: {}, math: {}", x, math_x);
    assert!(y >= math_y - 0.01 && y + image_height <= math_y + height + 0.01);
}

#[test]
fn the_image_stands_on_the_baseline_between_text() {
    let with = formula(
        "img_text",
        &format!(r#"<mtext id="t">ab<img id="i" src="{}">cd</mtext>"#, RED_40X30),
    );
    let text_only = formula("img_text_only", r#"<mtext id="t">abcd</mtext>"#);
    let [t_x, _, t_width, _] = box_of(&with, "t");
    let [i_x, i_y, _, i_height] = box_of(&with, "i");
    let [_, _, plain_width, _] = box_of(&text_only, "t");
    // the image is somewhere in the middle of the text
    assert!(i_x > t_x && i_x < t_x + t_width - 1.0, "i: {}, t: {} + {}", i_x, t_x, t_width);
    assert!((t_width - plain_width - 40.0).abs() < 0.5, "{} {}", t_width, plain_width);
    // its bottom edge is the baseline of the token, and the text is on it
    let baseline = i_y + i_height;
    let glyph_ys: Vec<f64> = math_glyph_ys(&with);
    assert!(!glyph_ys.is_empty());
    for glyph_y in glyph_ys {
        assert!((glyph_y - baseline).abs() < 0.5, "glyph: {}, baseline: {}", glyph_y, baseline);
    }
}

fn math_glyph_ys(dump: &Value) -> Vec<f64> {
    let mut ys = Vec::new();
    for run in dump["paint"]["text"].as_array().unwrap() {
        for op in run["ops"].as_array().unwrap() {
            if op["op"] == "transform" {
                ys.push(op["matrix"][5].as_f64().unwrap());
            }
        }
    }
    ys
}

#[test]
fn an_image_in_mi_and_its_css_size() {
    let sized = formula(
        "img_css",
        &format!(r#"<mi><img id="i" style="width: 20px" src="{}"></mi>"#, RED_40X30),
    );
    let [_, _, width, height] = box_of(&sized, "i");
    // the ratio of the image is kept when only one side is given
    assert!((width - 20.0).abs() < 0.01 && (height - 15.0).abs() < 0.01, "{} x {}", width, height);
    let [_, _, math_width, _] = box_of(&sized, "m");
    assert!((math_width - 20.0).abs() < 0.01, "math: {}", math_width);
}

#[test]
fn other_html_in_a_token_is_left_out() {
    let plain = formula("html_plain", "<mtext>ab</mtext>");
    let with_span = formula(
        "html_span",
        r#"<mtext>a<span id="s" style="border: 1px solid; padding: 2px">zzz</span>b</mtext>"#,
    );
    assert_eq!(box_of(&plain, "m")[2], box_of(&with_span, "m")[2]);
    assert!(find(&with_span["document"], "s").unwrap()["border_box"].is_null());
}

#[test]
fn inline_svg_in_a_fraction_and_a_square_root() {
    let svg = |id: &str| {
        format!(
            r##"<svg id="{}" width="30" height="20" viewBox="0 0 30 20"><rect width="30" height="20" fill="#639"/></svg>"##,
            id
        )
    };
    let plain = formula("svg_plain", "<mfrac><mtext>a</mtext><mtext>b</mtext></mfrac>");
    let with = formula(
        "svg_fraction",
        &format!(
            "<mfrac><mtext>{}</mtext><mtext>{}</mtext></mfrac><msqrt><mtext>{}</mtext></msqrt>",
            svg("top"), svg("bottom"), svg("root")
        ),
    );
    let [_, _, _, plain_height] = box_of(&plain, "m");
    let [top_x, top_y, top_width, top_height] = box_of(&with, "top");
    let [_, bottom_y, _, _] = box_of(&with, "bottom");
    let [_, _, root_width, root_height] = box_of(&with, "root");
    let [math_x, math_y, math_width, math_height] = box_of(&with, "m");
    assert_eq!((top_width, top_height), (30.0, 20.0));
    assert_eq!((root_width, root_height), (30.0, 20.0));
    // the numerator is above the denominator, and the fraction is taller than with text
    assert!(top_y + top_height <= bottom_y, "{} {}", top_y + top_height, bottom_y);
    assert!(math_height > plain_height + 10.0, "{} {}", math_height, plain_height);
    // everything is inside of the formula
    assert!(top_x >= math_x && top_x + top_width <= math_x + math_width);
    assert!(top_y >= math_y - 0.01 && top_y + top_height <= math_y + math_height + 0.01);
}

#[test]
fn vertical_align_moves_an_image_off_the_baseline() {
    // the distance from the baseline of the text up to the bottom edge of the image
    let raised = |name: &str, style: &str| {
        let dump = formula(
            name,
            &format!(r#"<mtext>ab<img id="i" style="{}" src="{}">cd</mtext>"#, style, RED_40X30),
        );
        let [_, y, _, height] = box_of(&dump, "i");
        let [_, math_y, _, math_height] = box_of(&dump, "m");
        let baseline = math_glyph_ys(&dump)[0];
        // the formula always has room for the image
        assert!(y >= math_y - 0.01 && y + height <= math_y + math_height + 0.01, "{}: {:?}", style, (y, height, math_y, math_height));
        (baseline - (y + height), y + height / 2.0, baseline)
    };
    let close = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 0.01, "{}: {} != {}", what, a, b);

    close(raised("va_baseline", "").0, 0.0, "baseline");
    close(raised("va_up", "vertical-align: 6px").0, 6.0, "6px up");
    close(raised("va_down", "vertical-align: -10px").0, -10.0, "10px down");
    // a percentage is of the line-height
    close(raised("va_percent", "line-height: 20px; vertical-align: 50%").0, 10.0, "50% of 20px");
    // `top`, `sub` and the like refer to a line box that a formula does not have
    close(raised("va_top", "vertical-align: top").0, 0.0, "top");
    // `middle` centers on the math axis: above the baseline, by a fraction of the font size
    let (_, middle, baseline) = raised("va_middle", "vertical-align: middle");
    let axis = baseline - middle;
    assert!(axis > 2.0 && axis < 8.0, "axis: {}", axis);
}

fn font_sizes(dump: &Value) -> Vec<f64> {
    let mut sizes = Vec::new();
    for run in dump["paint"]["text"].as_array().unwrap() {
        for op in run["ops"].as_array().unwrap() {
            if op["op"] == "font" {
                sizes.push(op["size"].as_f64().unwrap());
            }
        }
    }
    sizes
}

#[test]
fn script_sizes_follow_the_selected_math_font() {
    let dump = dump("script_metrics", r#"
        <math style='font-family: "TeX Gyre Heros", "Latin Modern Math"; font-size: 24px'>
          <msup><mi>w</mi><msup><mi>x</mi><msup><mi>y</mi><mi>z</mi></msup></msup></msup>
        </math>"#);
    let font = formel::shaper::Shaper::from_static(latin_modern_math(), 0).unwrap();
    assert!(fonts(&dump).iter().all(|name| name.contains("LatinModernMath")));
    let sizes = font_sizes(&dump);
    assert_eq!(sizes.len(), 4);
    for (depth, size) in sizes.into_iter().enumerate() {
        let expected = (24.0 * formel::host::script_scale_factor(&font, 0, depth as i32) * 16.0).round() / 16.0;
        assert!((size - f64::from(expected)).abs() < 0.01, "{size} != {expected}");
    }
}

#[test]
fn dotless_mathvariant_respects_font_feature_settings() {
    let glyphs = |name, token| {
        glyph_ids(&formula(name, &format!(
            r#"<mstyle style='font-family: "Latin Modern Math"'>{token}</mstyle>"#,
        )))
    };
    let dotless = glyphs("dotless_bold", r#"<mi mathvariant="bold">&#x131;</mi>"#);
    let dotted = glyphs("dotted_bold", r#"<mi mathvariant="bold">i</mi>"#);
    let disabled = glyphs("dotless_bold_disabled", r#"
        <mi mathvariant="bold" style='font-feature-settings: "dtls" 0'>&#x131;</mi>"#);
    assert_ne!(dotless, dotted);
    assert_eq!(disabled, dotted);
}

#[test]
fn accent_on_the_operator_makes_an_accent() {
    // pandoc's markup for \hat{x}: as in MathML 3, `accent` on the script's operator makes it an
    // accent, at the size of the base, when the <mover> has no `accent` of its own
    let sizes = |name: &str, math: &str| font_sizes(&formula(name, math));
    assert_eq!(sizes("accent_mover", r#"<mover accent="true"><mi>x</mi><mo>^</mo></mover>"#), [16.0, 16.0]);
    assert_eq!(sizes("accent_mo", r#"<mover><mi>x</mi><mo accent="true">^</mo></mover>"#), [16.0, 16.0]);
    assert_eq!(
        sizes("accent_mo_under", r#"<munder><mi>x</mi><mo accent="true">^</mo></munder>"#),
        [16.0, 16.0]
    );
    let implicit = sizes("accent_implicit", r#"<mover><mi>x</mi><mo>^</mo></mover>"#);
    assert_eq!(implicit, [16.0, 16.0]);
    let embellished = sizes("accent_embellished", r#"<mover><mi>x</mi><!-- skipped --><mrow><mspace/><mo>^</mo></mrow></mover>"#);
    assert_eq!(embellished, implicit);
    // the element's own attribute wins
    let overridden = sizes(
        "accent_false",
        r#"<mover accent="false"><mi>x</mi><mo accent="true">^</mo></mover>"#,
    );
    assert!(overridden[1] < 15.0, "{overridden:?}");
    let authored = sizes(
        "accent_author_depth",
        r#"<mover><mi>x</mi><mo style="math-depth: add(1)">^</mo></mover>"#,
    );
    assert_eq!(authored, overridden);

    let private = dump("accent_ua_only", r#"
        <style>mover:-umbruch-accent > mo { font-size: 4px }</style>
        <math><mover><mi>x</mi><mo>^</mo></mover></math>"#);
    assert_eq!(font_sizes(&private), implicit);
}

#[test]
fn mathcolor_applies_to_the_rule_and_author_css_overrides_it() {
    let dump = formula("mathcolor_rules", r#"
        <mfrac mathcolor="red"><mn>1</mn><mn>2</mn></mfrac>
        <mfrac mathcolor="red" style="color: blue"><mn>1</mn><mn>2</mn></mfrac>"#);
    let lines = dump["paint"]["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["color"], serde_json::json!([255, 0, 0, 255]));
    assert_eq!(lines[1]["color"], serde_json::json!([0, 0, 255, 255]));
}

#[test]
fn sized_radicals_keep_the_square_root_character_in_pdf() {
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, RenderOptions};

    let engine = Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() }).unwrap();
    let document = Document::new(
        r#"<!doctype html><style>math { font-size: 16pt }</style>
        <math display="block"><msqrt><mfrac><mi>a</mi><mi>b</mi></mfrac></msqrt></math>
        <math display="block"><mroot>
            <mfrac><mfrac><mi>a</mi><mi>b</mi></mfrac><mfrac><mi>c</mi><mi>d</mi></mfrac></mfrac>
            <mn>3</mn>
        </mroot></math>"#,
        DocumentKind::Html,
    );
    let rendered = engine.render(&document, &RenderOptions { no_compression: true, ..RenderOptions::default() }).unwrap();
    let pdf = String::from_utf8_lossy(&rendered.pdf);
    // The size variant maps directly to √. The assembly uses one replacement for all its glyphs.
    assert!(pdf.contains("<221A>"));
    assert_eq!(pdf.matches("/ActualText <FEFF221A>").count(), 1);
    assert!(!pdf.contains("<FFFD>"));
}
  
#[test]
fn fraction_rule_paints_over_the_math_background() {
    use umbruch::display_list::DisplayItem;
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};

    let engine = Engine::new(EngineConfig {
        system_fonts: false,
        ..EngineConfig::default()
    })
    .unwrap();
    let document = Document::new(
        r##"<!doctype html><math><mfrac mathbackground="#ffe08a"><mn>1</mn><mn>2</mn></mfrac></math>"##,
        DocumentKind::Html,
    );
    let pages = engine.layout(&document, &LayoutOptions::default()).unwrap().into_print_pages();
    let mut items = pages.pages[0].display_list.items();
    let background = items.find_map(|item| match item {
        DisplayItem::FilledRect(rect) => Some(*rect),
        _ => None,
    }).expect("fraction background");
    let rule = items.find_map(|item| match item {
        DisplayItem::LineString { points, .. } => Some(points),
        _ => None,
    }).expect("fraction rule must paint after the background");
    assert!(rule.iter().all(|point| {
        point.x >= background.x && point.x <= background.xmax()
            && point.y > background.y && point.y < background.ymax()
    }));
}

#[test]
fn accent_on_the_operator_cramps_the_base() {
    // the superscript of an accented base is lowered (cramped), as with `accent` on the <mover>
    let superscript_y = |name: &str, math: &str| {
        let ys = math_glyph_ys(&formula(name, math));
        ys[1] - ys[0]
    };
    let on_mover = superscript_y(
        "cramp_mover",
        r#"<mover accent="true"><msup><mi>x</mi><mn>2</mn></msup><mo>^</mo></mover>"#,
    );
    let on_mo = superscript_y(
        "cramp_mo",
        r#"<mover><msup><mi>x</mi><mn>2</mn></msup><mo accent="true">^</mo></mover>"#,
    );
    let none = superscript_y("cramp_none", r#"<mover accent="false"><msup><mi>x</mi><mn>2</mn></msup><mo>^</mo></mover>"#);
    assert!((on_mo - on_mover).abs() < 0.01, "on the operator: {on_mo}, on the mover: {on_mover}");
    assert!(on_mo > none + 1.0, "cramped: {on_mo}, not: {none}");
}

/// A formula whose outer box is an atomic inline, a float or a contained box is laid out as a box
/// of its own: its glyphs are where the box is, not at the origin of the page.
#[test]
fn formula_in_an_atomic_inline_is_placed_with_its_box() {
    let page = |name: &str, style: &str| {
        let html = format!(
            r#"<style>body {{ margin: 0; font-size: 20px }}</style>
               <p style="margin: 0">aa<math style="{style}"><mi>x</mi></math>bb</p>"#
        );
        let dump = dump(name, &html);
        let xs = math_glyph_xs(&dump);
        let ys = math_glyph_ys(&dump);
        assert_eq!((xs.len(), ys.len()), (1, 1), "{style}: one glyph");
        (xs[0], ys[0])
    };
    let (inline_x, inline_y) = page("atomic_inline", "display: inline");
    for (name, style) in [
        ("atomic_block", "display: inline-block"),
        ("atomic_contain", "display: inline-block; contain: layout"),
        ("atomic_absolute", "display: inline-block; position: absolute"),
        ("atomic_fixed", "display: inline-block; position: fixed"),
    ] {
        let (x, y) = page(name, style);
        if style.contains("absolute") || style.contains("fixed") {
            // out of the line: the box is at its static position, but it paints
            assert!(x.is_finite() && y.is_finite(), "{style}");
            continue;
        }
        assert!((x - inline_x).abs() < 0.5 && (y - inline_y).abs() < 0.5, "{style}: {x},{y} against {inline_x},{inline_y}");
    }
    // `position: relative` moves the box after it is placed
    let (x, y) = page("atomic_relative", "display: inline-block; position: relative; top: 10px; left: 5px");
    assert!((x - inline_x - 5.0).abs() < 0.5 && (y - inline_y - 10.0).abs() < 0.5, "{x},{y} against {inline_x},{inline_y}");
    // a float does not panic and stays on the page
    let (x, y) = page("atomic_float", "display: inline-block; float: left");
    assert!(x >= 0.0 && y >= 0.0);
}

#[test]
fn formula_in_an_atomic_inline_in_a_positioned_table_row() {
    dump(
        "atomic_in_row",
        r#"<table><tr style="position: relative; writing-mode: vertical-rl"><math style="display: inline-block"><mi>x</mi></math></tr></table>"#,
    );
}

/// A two-row table with a short and a long entry in each of its two columns, so that the
/// alignment of a column shows in the edges of the entries (`a1`/`a2` and `b1`/`b2`).
fn aligned_table(name: &str, wrapper_style: &str, table_attrs: &str, cell_a: &str, cell_b: &str) -> Value {
    dump(
        name,
        &format!(
            r#"<style>body {{ margin: 0 }}</style><div style="{wrapper_style}"><math display="block">
<mtable {table_attrs}>
<mtr><mtd {cell_a}><mi id="a1">a</mi></mtd><mtd {cell_b}><mn id="b1">1</mn></mtd></mtr>
<mtr><mtd {cell_a}><mi id="a2">aaaa</mi></mtd><mtd {cell_b}><mn id="b2">1000</mn></mtd></mtr>
</mtable></math></div>"#
        ),
    )
}

fn left(dump: &Value, id: &str) -> f64 {
    box_of(dump, id)[0]
}

fn right(dump: &Value, id: &str) -> f64 {
    let [x, _, width, _] = box_of(dump, id);
    x + width
}

const MATH_CORE_RIGHT: &str = r#"style="text-align: right;justify-items: end;padding-right: 0;""#;
const MATH_CORE_LEFT: &str = r#"style="text-align: left;justify-items: start;padding-left: 0;""#;

#[test]
fn justify_items_aligns_the_cells_of_a_table_like_columnalign() {
    // what math-core writes for `aligned`: right-aligned left column, left-aligned right column
    let dump = aligned_table("justify_items", "", "", MATH_CORE_RIGHT, MATH_CORE_LEFT);
    assert!((right(&dump, "a1") - right(&dump, "a2")).abs() < 0.2, "a1 and a2 do not end together");
    assert!(left(&dump, "a1") > left(&dump, "a2") + 1.0, "the short entry is not pushed to the right");
    assert!((left(&dump, "b1") - left(&dump, "b2")).abs() < 0.2, "b1 and b2 do not start together");
    // all the same table as with the attribute of MathML 3
    let reference = aligned_table(
        "justify_items_reference",
        "",
        r#"columnalign="right left""#,
        r#"style="padding-right: 0""#,
        r#"style="padding-left: 0""#,
    );
    for id in ["a1", "a2", "b1", "b2"] {
        assert!(
            (left(&dump, id) - left(&reference, id)).abs() < 0.2,
            "{id} is not where columnalign puts it"
        );
    }
}

#[test]
fn justify_items_center_overrides_the_columnalign_of_the_table() {
    let dump = aligned_table("justify_items_center", "", r#"columnalign="left""#, r#"style="justify-items: center""#, "");
    let (a1, a2) = (box_of(&dump, "a1"), box_of(&dump, "a2"));
    assert!(((a1[0] + a1[2] / 2.0) - (a2[0] + a2[2] / 2.0)).abs() < 0.2, "column 1 is not centered");
    // the second column has no `justify-items` and keeps the `columnalign` of the table
    assert!((left(&dump, "b1") - left(&dump, "b2")).abs() < 0.2, "column 2 is not left-aligned");
}

#[test]
fn columnalign_of_a_cell_wins_over_justify_items() {
    let dump = aligned_table(
        "columnalign_wins",
        "",
        "",
        r#"columnalign="left" style="justify-items: end""#,
        "",
    );
    assert!((left(&dump, "a1") - left(&dump, "a2")).abs() < 0.2, "column 1 is not left-aligned");
}

#[test]
fn justify_items_is_not_inherited_by_the_cells() {
    // set on a container around the table, it does not align the cells
    let dump = aligned_table("justify_items_inherited", "justify-items: end", "", "", "");
    let (a1, a2) = (box_of(&dump, "a1"), box_of(&dump, "a2"));
    assert!(((a1[0] + a1[2] / 2.0) - (a2[0] + a2[2] / 2.0)).abs() < 0.2, "column 1 is not centered");
}

#[test]
fn justify_items_start_follows_the_direction_of_the_cell() {
    let dump = aligned_table("justify_items_rtl", "direction: rtl", "", r#"style="justify-items: start""#, "");
    assert!((right(&dump, "a1") - right(&dump, "a2")).abs() < 0.2, "start is not the right edge in rtl");
}

/// `a + b + c/d = e + f`, whose fraction is higher than the rest.
const LONG: &str = "<mi>a</mi><mo>+</mo><mi>b</mi><mo>+</mo><mfrac><mi>c</mi><mi>d</mi></mfrac><mo id=\"eq\">=</mo>\
    <mi id=\"e\">e</mi><mo>+</mo><mi id=\"f\">f</mi>";

/// A paragraph as wide as `width` with a formula and text around it.
fn paragraph(name: &str, width: &str, before: &str, math: &str, after: &str) -> Value {
    dump(
        name,
        &format!(
            r#"<style>body {{ margin: 0 }} p {{ margin: 0; font-size: 16px }}</style>
               <p id="p" style="width: {width}">{before}{math}{after}</p>"#
        ),
    )
}

#[test]
fn a_formula_breaks_after_a_relation() {
    let math = format!("<math>{LONG}</math>");
    let whole = paragraph("break_whole", "400px", "", &math, "");
    let broken = paragraph("break_relation", "90px", "", &math, "");
    let (eq, e, f) = (box_of(&broken, "eq"), box_of(&broken, "e"), box_of(&broken, "f"));
    assert!(e[1] > eq[1] + eq[3], "`e` is below the `=`: {eq:?} {e:?}");
    // the space behind the operator is gone, and the rest of the formula is as it was (up to the
    // rounding of the positions, 1/16 px)
    assert!((e[0] - box_of(&broken, "p")[0]).abs() < 0.01, "{e:?}");
    let distance = |dump: &Value| box_of(dump, "f")[0] - box_of(dump, "e")[0];
    assert!((distance(&whole) - distance(&broken)).abs() < 0.07, "{} {}", distance(&whole), distance(&broken));
    let raise = box_of(&whole, "f")[1] - box_of(&whole, "e")[1];
    assert!((f[1] - e[1] - raise).abs() < 0.13, "{f:?} {e:?} {raise}");
}

#[test]
fn a_line_is_only_as_high_as_its_part_of_a_formula() {
    let height_of = |name: &str, width: &str, body: &str| height(&paragraph(name, width, "", body, ""), "p");
    let whole = height_of("height_whole", "400px", &format!("<math>{LONG}</math>"));
    let plain = height_of("height_plain", "400px", "<math><mi>e</mi><mo>+</mo><mi>f</mi></math>");
    let broken = height_of("height_broken", "90px", &format!("<math>{LONG}</math>"));
    assert!(whole > plain + 1.0);
    assert!((broken - whole - plain).abs() < 0.001, "{broken} against {whole} + {plain}");
}

/// A formula with more than one break at the end of a paragraph, where the end of the
/// paragraph is the end of the last of its runs.
#[test]
fn a_formula_breaks_more_than_once() {
    let math = r#"<math><mi id="a">x</mi><mo>=</mo><mi id="b">x</mi><mo>=</mo><mi id="c">x</mi><mo>=</mo><mi id="d">x</mi></math>"#;
    for (name, after) in [("thrice_end", ""), ("thrice_text", " and text")] {
        let dump = paragraph(name, "30px", "", math, after);
        let y: Vec<f64> = ["a", "b", "c", "d"].iter().map(|id| box_of(&dump, id)[1]).collect();
        assert!(y.windows(2).all(|pair| pair[1] > pair[0] + 10.0), "{name}: {y:?}");
    }
}

#[test]
fn a_formula_is_not_broken_where_the_text_has_a_good_break() {
    let text = "Some words that are followed by a formula and by more words after it, so that there is room to choose. ";
    let math = r#"<math><mi id="l">n</mi><mo>=</mo><mn id="r">5</mn></math>"#;
    // (in a narrower column a line can be so loose without a break in the formula that the break is better)
    for width in (300..500).step_by(20) {
        let dump = paragraph(&format!("good_{width}"), &format!("{width}px; text-align: justify; hyphens: auto"), text, math, &format!(" {text}"));
        assert!((box_of(&dump, "l")[1] - box_of(&dump, "r")[1]).abs() < 5.0, "broken at {width}px");
    }
}

#[test]
fn formulas_that_do_not_break() {
    let height_at = |name: &str, width: &str, attributes: &str| {
        height(&paragraph(name, width, "", &format!("<math {attributes}>{LONG}</math>"), ""), "p")
    };
    let whole = height_at("atomic_whole", "400px", "");
    assert_eq!(height_at("atomic_nowrap", "90px", r#"style="white-space: nowrap""#), whole);
    assert_eq!(height_at("atomic_nowrap_p", "90px; white-space: nowrap", ""), whole);
    let nobreak = LONG.replace("<mo", r#"<mo linebreak="nobreak""#);
    let dump = paragraph("atomic_nobreak", "90px", "", &format!("<math>{nobreak}</math>"), "");
    assert_eq!(height(&dump, "p"), whole);
    // a group with a background is painted in one piece
    let group = format!(r#"<math><mrow style="background: yellow">{LONG}</mrow></math>"#);
    assert_eq!(height(&paragraph("atomic_group", "90px", "", &group, ""), "p"), whole);
}

#[test]
fn a_forced_break_in_a_formula() {
    let math = r#"<math><mi id="x">x</mi><mo linebreak="newline">=</mo><mi id="y">y</mi></math>"#;
    let dump = paragraph("newline", "400px", "", math, " text");
    assert!(box_of(&dump, "y")[1] > box_of(&dump, "x")[1] + 10.0);
}

/// The breaks of a formula do not make a box narrower that is as wide as its content needs.
#[test]
fn a_formula_keeps_its_min_content_width() {
    let width = |name: &str, style: &str| {
        let html = format!(r#"<style>body {{ margin: 0 }}</style><div id="m" style="width: min-content"><math style="{style}">{LONG}</math></div>"#);
        box_of(&dump(name, &html), "m")[2]
    };
    assert_eq!(width("min_content", ""), width("min_content_nowrap", "white-space: nowrap"));
}

#[test]
fn every_part_of_a_formula_has_its_background_and_link() {
    let math = format!(r#"<a href="https://example.com/"><math style="background: #ff0000">{LONG}</math></a>"#);
    let dump = paragraph("parts_background", "90px", "", &math, "");
    let rects: Vec<&Value> = dump["paint"]["rects"].as_array().unwrap().iter().collect();
    assert_eq!(rects.len(), 2, "{rects:?}");
    let pdf = std::fs::read(crate::common::pdf_dir().join("mathml__parts_background.pdf")).unwrap();
    let pdf = String::from_utf8_lossy(&common::expand_object_streams(&pdf)).into_owned();
    assert_eq!(pdf.matches("/URI (https://example.com/)").count(), 2);
}

/// A page can end inside of a formula. Its parts are content of one `Formula`.
#[test]
fn a_formula_continues_on_the_next_page() {
    let html = format!(
        r#"<html lang="en"><title>t</title><style>@page {{ size: 90px 40px; margin: 0 }} body {{ margin: 0 }}
           p {{ margin: 0; orphans: 1; widows: 1 }}</style><p id="p"><math id="m">{LONG}</math></p>"#
    );
    let dump = dump("two_pages", &html);
    let pages: Vec<u64> = dump["paint"]["text"].as_array().unwrap().iter()
        .filter(|text| !text["pieces"].as_array().unwrap().is_empty())
        .map(|text| text["page"].as_u64().unwrap())
        .collect();
    assert!(pages.contains(&0) && pages.contains(&1), "{pages:?}");
    let pdf = std::fs::read(crate::common::pdf_dir().join("mathml__two_pages.pdf")).unwrap();
    let pdf = String::from_utf8_lossy(&common::expand_object_streams(&pdf)).into_owned();
    assert_eq!(pdf.matches("/S /Formula").count() + pdf.matches("/S/Formula").count(), 1);
}

/// An image in a token is painted with the part of the formula that it is in.
#[test]
fn an_image_in_the_second_part_of_a_formula() {
    let image = r#"<img id="i" width="10" height="10" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/%3E">"#;
    let math = format!(r#"<math>{LONG}<mo>=</mo><mtext>{image}</mtext></math>"#);
    let dump = paragraph("part_image", "90px", "", &math, "");
    let (e, image) = (box_of(&dump, "e"), box_of(&dump, "i"));
    assert!(image[1] + image[3] > e[1], "{e:?} {image:?}");
}

/// A `<wbr>` or a zero width space in front of a formula is a break opportunity, like one in
/// front of text.
#[test]
fn wbr_in_front_of_a_formula() {
    let math = r#"<math style="white-space: nowrap"><mi>x</mi><mo>=</mo><mi>y</mi></math>"#;
    let lines = |name: &str, content: &str| {
        let html = format!(
            r#"<style>body {{ margin: 0 }} p {{ margin: 0; width: 100px; font: 32px/40px serif }} math {{ line-height: 1 }}</style>
               <p id="p">{content}</p>"#
        );
        height(&dump(name, &html), "p") / 40.0
    };
    for (name, content, expected) in [
        ("wbr_between", format!("{math}<wbr>{math}"), 2.0),
        ("wbr_text", format!("text<wbr>{math}"), 2.0),
        ("wbr_character", format!("text&#8203;{math}"), 2.0),
        ("wbr_span", format!("{math}<span><wbr></span><span></span>{math}"), 2.0),
        ("wbr_twice", format!("{math}<wbr><wbr>{math}"), 2.0),
        // no opportunity, or not a second one
        ("wbr_none", format!("{math}{math}"), 1.0),
        ("wbr_nowrap", format!(r#"<span style="white-space: nowrap">{math}<wbr>{math}</span>"#), 1.0),
        ("wbr_space", format!("text <wbr>{math}"), 2.0),
        // no empty line in front of a formula that is too wide
        ("wbr_first", format!("<wbr>{}", math.replace("<mi>y</mi>", "<mi>y</mi><mo>=</mo><mi>z</mi><mo>=</mo><mi>w</mi>")), 1.0),
        ("wbr_after_br", format!("x<br><wbr>{}", math.replace("<mi>y</mi>", "<mi>y</mi><mo>=</mo><mi>z</mi><mo>=</mo><mi>w</mi>")), 2.0),
    ] {
        assert_eq!(lines(name, &content), expected, "{name}");
    }
}
