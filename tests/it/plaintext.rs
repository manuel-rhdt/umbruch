//! The direction of the lines of `unicode-bidi: plaintext`, and what a forced line break does to
//! bidirectional text.

use crate::common;

use serde_json::Value;

fn dump(name: &str, body: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    std::fs::write(
        &input,
        format!("<style>@page {{ size: 400px 300px; margin: 0 }} body {{ margin: 0; font: 20px/30px 'DejaVu Sans' }} div {{ width: 300px }}</style>{body}"),
    )
    .unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// For every line of the document with text: whether it touches the left and the right edge of the
/// 300px wide `div`.
fn edges(dump: &Value) -> Vec<(bool, bool)> {
    dump["fragment_tree"]["fragments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fragment| fragment["kind"] == "line")
        .map(|line| {
            let (x, width) = (line["rect"][0].as_f64().unwrap(), line["rect"][2].as_f64().unwrap());
            (x.abs() < 0.1, (x + width - 300.0).abs() < 0.1)
        })
        .collect()
}

const LEFT: (bool, bool) = (true, false);
const RIGHT: (bool, bool) = (false, true);

#[test]
fn every_line_of_plaintext_is_aligned_by_its_own_direction() {
    let expected = [LEFT, RIGHT, LEFT];
    let breaks = dump("breaks", "<div style='unicode-bidi: plaintext'>abc<br>שלום<br>abc</div>");
    assert_eq!(edges(&breaks), expected);
    let in_a_span = dump("span", "<div style='unicode-bidi: plaintext'><span>abc<br>שלום</span><br>abc</div>");
    assert_eq!(edges(&in_a_span), expected);
    let lines = dump("pre", "<div style='unicode-bidi: plaintext; white-space: pre-wrap'>abc\nשלום\nabc</div>");
    assert_eq!(edges(&lines), expected);
    // the lines that a paragraph wraps into have its direction
    let wrapped = dump("wrapped", "<div style='unicode-bidi: plaintext'>abc<br>שלום abcdefghijklmno abcdefghijklmno</div>");
    assert_eq!(edges(&wrapped), [LEFT, RIGHT, RIGHT]);
}

#[test]
fn a_line_without_strong_characters_goes_with_the_line_in_front_of_it() {
    let dump = dump(
        "neutral",
        "<div style='direction: rtl; unicode-bidi: plaintext'>!<br>abc<br>!<br>שלום<br>!</div>",
    );
    assert_eq!(edges(&dump), [RIGHT, LEFT, LEFT, RIGHT, RIGHT]);
}

#[test]
fn text_that_is_not_plaintext_has_one_direction() {
    let dump = dump("block", "<div>abc<br>שלום<br>abc</div>");
    assert_eq!(edges(&dump), [LEFT, LEFT, LEFT]);
}
