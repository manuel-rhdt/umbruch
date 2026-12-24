use crate::common;

use serde_json::Value;

fn dump(name: &str, width: u32, hyphens: &str, text: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{}.html", name));
    std::fs::write(
        &input,
        format!(
            "<style>body {{ margin: 0 }}</style><div style=\"width: {}px; margin: 0; hyphens: {}\">{}</div>",
            width, hyphens, text
        ),
    )
    .unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(
            crate::common::pdf_dir()
                .join(format!("hyphenation__{}.pdf", name)),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn count_newlines(dump: &Value) -> usize {
    dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|paragraph| paragraph["ops"].as_array().unwrap())
        .filter(|op| op["op"] == "newline")
        .count()
}

fn count_glyphs(dump: &Value) -> usize {
    dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|paragraph| paragraph["ops"].as_array().unwrap())
        .map(|op| match op["op"].as_str() {
            Some("glyphs") => op["glyphs"].as_array().unwrap().len(),
            Some("kerned") => op["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_array)
                .map(Vec::len)
                .sum(),
            _ => 0,
        })
        .sum()
}

#[test]
fn auto_hyphenates_english_words_and_paints_hyphens() {
    let automatic = dump("auto", 55, "auto", "representation");
    let disabled = dump("none", 55, "none", "representation");

    assert!(count_newlines(&automatic) > 0, "{automatic}");
    assert_eq!(count_newlines(&disabled), 0, "{disabled}");
    assert!(count_glyphs(&automatic) > count_glyphs(&disabled));
}

#[test]
fn manual_mode_honors_soft_hyphens() {
    let manual = dump("manual", 40, "manual", "one\u{00ad}two");
    let disabled = dump("manual-none", 40, "none", "one\u{00ad}two");

    assert!(count_newlines(&manual) > 0, "{manual}");
    assert_eq!(count_newlines(&disabled), 0, "{disabled}");
    assert!(count_glyphs(&manual) > count_glyphs(&disabled));
}

#[test]
fn the_language_chooses_the_dictionary() {
    let english = dump("lang_en", 55, "auto", r#"<span lang="en">representation</span>"#);
    let british = dump("lang_en_gb", 55, "auto", r#"<span lang="en-GB">representation</span>"#);
    let none = dump("lang_none", 55, "none", "representation");
    assert!(count_glyphs(&english) > count_glyphs(&none));
    // British English falls back to the American dictionary, which is the one embedded
    assert!(count_glyphs(&british) > count_glyphs(&none));
}
/// `dump` with more declarations on the element, and the text inside of a `span` that does not
/// have them (so that what is inherited shows).
fn dump_with(name: &str, width: u32, css: &str, text: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{}.html", name));
    std::fs::write(
        &input,
        format!(
            "<style>body {{ margin: 0 }}</style><div style=\"width: {width}px; margin: 0; {css}\"><span>{text}</span></div>"
        ),
    )
    .unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("hyphenation__{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn hyphenate_character_is_the_text_at_the_end_of_the_line() {
    let text = "one\u{00ad}two";
    let glyphs = |name: &str, css: &str| {
        let dump = dump_with(name, 40, &format!("hyphens: manual; {css}"), text);
        assert!(count_newlines(&dump) > 0, "{css}: the word is not broken: {dump}");
        count_glyphs(&dump)
    };
    let automatic = glyphs("hc_auto", "hyphenate-character: auto");
    // (six letters, and the hyphen)
    assert_eq!(automatic, 7);
    assert_eq!(glyphs("hc_initial", ""), automatic);
    // the text replaces the hyphen, which can have several characters, and none
    assert_eq!(glyphs("hc_string", "hyphenate-character: 'xyz'"), 9);
    assert_eq!(glyphs("hc_single", "hyphenate-character: '~'"), 7);
    assert_eq!(glyphs("hc_empty", "hyphenate-character: ''"), 6);
    // an invalid value is ignored
    assert_eq!(glyphs("hc_invalid", "hyphenate-character: xyz"), automatic);
}

#[test]
fn hyphenate_character_is_inherited_and_works_with_automatic_hyphenation() {
    // (the style is on the `div`; the text is in a `span` in it)
    let dump = dump_with("hc_inherit", 55, "hyphens: auto; hyphenate-character: 'xyz'", "representation");
    // (14 letters, and the three characters of the hyphen at the end of every line but the last)
    let breaks = count_newlines(&dump);
    assert!(breaks > 0);
    assert_eq!(count_glyphs(&dump), 14 + 3 * breaks, "{dump}");
}

/// The `(x, width)` of the lines, and the texts of the pieces that are not empty.
fn lines_and_pieces(dump: &Value) -> (Vec<(f64, f64)>, Vec<String>) {
    let lines = dump["fragment_tree"]["fragments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fragment| fragment["kind"] == "line")
        .map(|line| (line["rect"][0].as_f64().unwrap(), line["rect"][2].as_f64().unwrap()))
        .collect();
    let pieces = dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|paragraph| paragraph["pieces"].as_array().unwrap())
        .map(|piece| piece["text"].as_str().unwrap().to_owned())
        .filter(|text| !text.is_empty())
        .collect();
    (lines, pieces)
}

#[test]
fn a_soft_hyphen_can_be_at_the_start_of_the_text_of_an_element() {
    let of = |name: &str, text: &str| lines_and_pieces(&dump(name, 45, "manual", text));
    let (lines, pieces) = of("soft_inside", "high&shy;way");
    assert_eq!(lines.len(), 2);
    assert_eq!(pieces, ["high", "\u{ad}", "way"]);
    for (name, text) in [
        ("soft_behind_span", "<span>high</span>&shy;way"),
        ("soft_own_span", "high<span>&shy;</span>way"),
        ("soft_starts_span", "high<span>&shy;way</span>"),
        ("soft_behind_empty", "high<span></span>&shy;way"),
    ] {
        assert_eq!(of(name, text), (lines.clone(), pieces.clone()), "{text}");
    }
    // not where no word is in front of it
    assert_eq!(of("soft_first", "<span>&shy;</span>highway").0.len(), 1);
    // nor where the text is not hyphenated
    let none = dump("soft_none", 45, "none", "high<span>&shy;</span>way");
    assert_eq!(lines_and_pieces(&none).0.len(), 1);
}
