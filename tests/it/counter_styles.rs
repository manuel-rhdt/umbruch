//! Tests for `@counter-style`, the predefined counter styles and `symbols()`, read from the text
//! runs of the layout dump (the markers of list items are in it, before their content).

use crate::common;

use serde_json::Value;

fn runs(name: &str, html: &str) -> Vec<String> {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("counter_styles_{name}.html"));
    std::fs::write(&input, html).unwrap();
    let result = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("counter_styles_{name}.pdf")))
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let dump: Value = serde_json::from_slice(&result.stdout).unwrap();

    fn walk(node: &Value, out: &mut Vec<String>) {
        for key in ["marker", "text"] {
            if let Some(text) = node[key].as_str().filter(|text| !text.is_empty()) {
                out.push(text.to_owned());
            }
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, out);
        }
    }
    let mut out = vec![];
    walk(&dump["document"], &mut out);
    out
}

/// The markers of a list of `items` items with the `list-style-type` and the style sheet.
fn markers(name: &str, sheet: &str, list_style: &str, items: usize) -> Vec<String> {
    let list: String = (0..items).map(|_| "<li>x</li>").collect();
    let all = runs(name, &format!("<style>{sheet} ol {{ list-style-type: {list_style} }}</style><ol>{list}</ol>"));
    all.into_iter().filter(|text| text != "x").collect()
}

#[test]
fn predefined_styles_other_than_the_basic_ones() {
    assert_eq!(markers("greek", "", "lower-greek", 3), ["α.", "β.", "γ."]);
    assert_eq!(markers("georgian", "", "georgian", 2), ["ა.", "ბ."]);
    assert_eq!(markers("hebrew", "", "hebrew", 3), ["א.", "ב.", "ג."]);
    assert_eq!(markers("leading_zero", "", "decimal-leading-zero", 2), ["01.", "02."]);
    assert_eq!(markers("thai", "", "thai", 2), ["๑.", "๒."]);
    assert_eq!(markers("latin", "", "upper-latin", 2), ["A.", "B."]);
    assert_eq!(markers("armenian", "", "upper-armenian", 2), ["Ա.", "Բ."]);
    assert_eq!(markers("cjk", "", "cjk-decimal", 2), ["一、", "二、"]);
    assert_eq!(markers("hiragana", "", "hiragana", 2), ["あ、", "い、"]);
    assert_eq!(markers("closed", "", "disclosure-closed", 1), ["\u{25B8}"]);
}

#[test]
fn the_names_of_styles_are_not_case_sensitive_for_the_predefined_ones() {
    assert_eq!(markers("case", "", "LOWER-ROMAN", 2), ["i.", "ii."]);
}

#[test]
fn a_symbolic_style_repeats_its_symbols() {
    let sheet = "@counter-style notes { system: symbolic; symbols: '*' '\\2020'; suffix: ' ' }";
    assert_eq!(markers("symbolic", sheet, "notes", 5), ["*", "†", "**", "††", "***"]);
}

#[test]
fn prefix_suffix_pad_and_negative_are_part_of_the_marker() {
    let sheet = "@counter-style padded { system: numeric; symbols: '0' '1' '2' '3' '4' '5' '6' '7' '8' '9'; \
                 prefix: '['; suffix: ']'; pad: 3 '0' }";
    assert_eq!(markers("padded", sheet, "padded", 2), ["[001]", "[002]"]);
}

#[test]
fn an_additive_style_writes_the_largest_weights_first() {
    let sheet = "@counter-style tally { system: additive; additive-symbols: 5 'V', 1 'I'; suffix: '' }";
    assert_eq!(markers("additive", sheet, "tally", 7)[4..], ["V", "VI", "VII"]);
}

#[test]
fn a_value_out_of_the_range_uses_the_fallback() {
    let sheet = "@counter-style few { system: cyclic; symbols: 'a'; range: 1 2; fallback: upper-roman; suffix: '' }";
    assert_eq!(markers("range", sheet, "few", 4), ["a", "a", "III", "IV"]);
}

#[test]
fn a_style_can_extend_another_one() {
    let sheet = "@counter-style paren { system: extends lower-alpha; suffix: ')' }";
    assert_eq!(markers("extends", sheet, "paren", 3), ["a)", "b)", "c)"]);
}

#[test]
fn an_author_style_replaces_a_predefined_one_that_may_be_replaced() {
    let sheet = "@counter-style upper-roman { system: cyclic; symbols: 'R'; suffix: '' }";
    assert_eq!(markers("override", sheet, "upper-roman", 2), ["R", "R"]);
    // (`decimal` and the bullets cannot be)
    let sheet = "@counter-style decimal { system: cyclic; symbols: 'R'; suffix: '' }";
    assert_eq!(markers("reserved", sheet, "decimal", 2), ["1.", "2."]);
}

#[test]
fn a_rule_without_the_symbols_of_its_system_is_ignored() {
    let sheet = "@counter-style broken { system: cyclic }";
    // (the name is no style: the marker is decimal)
    assert_eq!(markers("broken", sheet, "broken", 2), ["1.", "2."]);
}

#[test]
fn symbols_makes_a_style_in_place() {
    assert_eq!(markers("symbols", "", "symbols(cyclic '*' '-')", 3), ["*", "-", "*"]);
    assert_eq!(markers("symbols_default", "", "symbols('a' 'b')", 3), ["a", "b", "aa"]);
}

#[test]
fn list_style_takes_a_style_and_a_position_in_any_order() {
    let sheet = "@counter-style steps { system: cyclic; symbols: '>'; suffix: '' } ol { list-style: inside steps }";
    let runs = runs("shorthand", &format!("<style>{sheet}</style><ol><li>x</li></ol>"));
    assert!(runs.iter().any(|text| text.starts_with('>')), "{runs:?}");
}

#[test]
fn counter_writes_the_representation_without_prefix_and_suffix() {
    let sheet = "@counter-style paren { system: extends decimal; prefix: '('; suffix: ')' } \
                 h2 { counter-increment: h } h2::before { content: counter(h, paren) '|' counter(h, lower-greek) '|' \
                 counter(h, symbols(cyclic 'a' 'b')) }";
    let runs = runs("counter", &format!("<style>{sheet}</style><h2>x</h2><h2>y</h2>"));
    assert!(runs.contains(&"1|α|a".to_string()), "{runs:?}");
    assert!(runs.contains(&"2|β|b".to_string()), "{runs:?}");
}

#[test]
fn counters_joins_the_values_in_the_style() {
    let sheet = "ol { counter-reset: n } li { counter-increment: n } li::before { content: counters(n, '.', upper-roman) ' ' }";
    let runs = runs("counters", &format!("<style>{sheet}</style><ol><li>x<ol><li>y</li></ol></li></ol>"));
    assert!(runs.contains(&"I ".to_string()), "{runs:?}");
    assert!(runs.contains(&"I.I ".to_string()), "{runs:?}");
}

#[test]
fn a_name_without_a_style_is_decimal() {
    let sheet = "h2 { counter-increment: h } h2::before { content: counter(h, nothing-like-it) }";
    let runs = runs("unknown", &format!("<style>{sheet}</style><h2>x</h2>"));
    assert!(runs.contains(&"1".to_string()), "{runs:?}");
}
