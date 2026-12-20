//! The tests of named strings of web-platform-tests (`tests/wpt/css/css-gcpm`): `string-set`
//! and `string()` (CSS GCPM 3, 1.1). They are manual tests, which say in words what the running
//! heads should read ("Test passes if “1” appears in the running head"): this module renders
//! them as they are and checks the text of the margin boxes of every page.

use super::common;
use serde_json::Value;

/// The layout of the test `name` of `css/css-gcpm`.
fn dump(name: &str) -> Value {
    let input = common::wpt_root().join("css/css-gcpm").join(format!("{name}.html"));
    let dir = common::tmp_dir(module_path!());
    std::fs::create_dir_all(dir).unwrap();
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

/// The texts of the margin boxes of every page, in the order in which they are drawn.
fn margin_texts(dump: &Value) -> Vec<Vec<String>> {
    let runs = dump["paint"]["text"].as_array().unwrap();
    let pages = runs.iter().map(|run| run["page"].as_u64().unwrap() + 1).max().unwrap();
    (0..pages)
        .map(|page| {
            runs.iter()
                .filter(|run| run["page"] == page && run["ops"][0]["op"] == "artifact")
                .map(|run| {
                    run["pieces"].as_array().unwrap().iter().map(|piece| piece["text"].as_str().unwrap()).collect()
                })
                .collect()
        })
        .collect()
}

/// Checks that the test has a page for every entry of `expected`, with these margin texts.
fn check(name: &str, expected: &[&[&str]]) {
    let texts = margin_texts(&dump(name));
    assert_eq!(texts, expected, "{name}: the margin boxes of the pages");
}

#[test]
fn string_set_001_string() {
    check("string-set-001", &[&["hello, world"]]);
}

#[test]
fn string_set_002_content() {
    check("string-set-002", &[&["Chapter Title"]]);
}

#[test]
fn string_set_003_content_text() {
    check("string-set-003", &[&["Chapter Title"]]);
}

#[test]
fn string_set_004_content_first_letter() {
    check("string-set-004", &[&["C"]]);
}

#[test]
fn string_set_005_counter_page() {
    check("string-set-005", &[&["1"]]);
}

#[test]
fn string_set_006_content_before() {
    check("string-set-006", &[&["before-"]]);
}

#[test]
fn string_set_007_content_after() {
    check("string-set-007", &[&["-after"]]);
}

#[test]
fn string_set_008_several_strings_of_one_element() {
    // `@top-left`, `@top-center`, `@top-right`
    check("string-set-008", &[&["Chapter Title", "C", "Chapter Title"]]);
}

#[test]
fn string_set_009_counters_page_and_pages() {
    check("string-set-009", &[&["1 of 1"]]);
}

#[test]
fn string_set_010_display_none() {
    check("string-set-010", &[&["Chapter Title"]]);
}

#[test]
fn string_set_011_display_none_on_two_pages() {
    check("string-set-011", &[&["Chapter One Title"], &["Chapter Two Title"]]);
}

#[test]
fn string_set_012_attr() {
    check("string-set-012", &[&["Hello, World"]]);
}

#[test]
fn using_strings_001_first_is_the_default() {
    check("using-strings-001", &[&["Section One"]]);
}

#[test]
fn using_strings_002_last() {
    check("using-strings-002", &[&["Section Six"]]);
}

#[test]
fn using_strings_003_start() {
    // Page one starts with a paragraph, so it has the entry value, which is empty; page two
    // starts with Section Two; page three starts with the paragraph of Section Four (the `h2`
    // has `page-break-after`), so it has the entry value, Section Four.
    check("using-strings-003", &[&[], &["Section Two"], &["Section Four"]]);
}

#[test]
fn using_strings_004_first_except() {
    check("using-strings-004", &[&[], &["Chapter Title"], &["Chapter Title"], &["Chapter Title"]]);
}

#[test]
fn using_strings_005_last() {
    check("using-strings-005", &[&["Section One"], &["Section Three"], &["Section Six"]]);
}
