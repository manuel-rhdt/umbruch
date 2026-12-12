//! The `:lang()` and `:dir()` selectors: the rule that matches changes the width of a `<div>`.

use crate::common;

/// The widths (in CSS pixels) of the `<div>` elements of `html`, in tree order.
fn widths(name: &str, html: &str) -> Vec<f64> {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("lang_dir__{name}.html"));
    let output = dir.join(format!("lang_dir__{name}.pdf"));
    let layout = dir.join(format!("lang_dir__{name}.json"));
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-system-fonts", "--dump-layout"])
        .arg(&layout)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{log}");
    assert!(!log.contains("Could not parse CSS rule"), "{log}");
    let dump: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(layout).unwrap()).unwrap();
    fn collect(node: &serde_json::Value, out: &mut Vec<f64>) {
        if node["tag"] == "div" {
            out.push(node["border_box"]["width"].as_f64().unwrap());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect(child, out);
        }
    }
    let mut out = vec![];
    collect(&dump["document"], &mut out);
    out
}

#[test]
fn lang_matches_the_language_of_the_element_and_of_its_ancestors() {
    let w = widths(
        "lang_inherited",
        "<html lang=en><style>div{width:10px} div:lang(en){width:20px} div:lang(fr){width:30px}</style>\
         <body><div></div><div lang=fr></div><section lang=fr><div></div></section><div lang=de></div></body></html>",
    );
    assert_eq!(w, [20.0, 30.0, 30.0, 10.0]);
}

#[test]
fn lang_is_a_prefix_match_on_the_subtags_and_ignores_the_case() {
    let w = widths(
        "lang_prefix",
        "<style>div{width:10px} div:lang(en){width:20px} div:lang(de-CH){width:30px}</style>\
         <div lang=en-GB></div><div lang=EN></div><div lang=de></div><div lang=de-ch></div><div lang=de-Latn-CH></div><div lang=eng></div>",
    );
    assert_eq!(w, [20.0, 20.0, 10.0, 30.0, 30.0, 10.0]);
}

#[test]
fn lang_takes_a_list_strings_and_wildcards() {
    let w = widths(
        "lang_list",
        "<style>div{width:10px} div:lang(fr, \"de\"){width:20px} div:lang(\"*-CH\"){width:30px}</style>\
         <div lang=fr></div><div lang=de-AT></div><div lang=it-CH></div><div lang=it></div>",
    );
    assert_eq!(w, [20.0, 20.0, 30.0, 10.0]);
}

#[test]
fn lang_with_an_empty_string_matches_what_has_no_language() {
    let w = widths(
        "lang_empty",
        "<style>div{width:10px} div:lang(\"\"){width:20px}</style><div></div><div lang=en></div><div lang=\"\"></div>",
    );
    assert_eq!(w, [20.0, 10.0, 20.0]);
}

#[test]
fn dir_follows_the_dir_attribute_and_is_inherited() {
    let w = widths(
        "dir_attribute",
        "<style>div{width:10px} div:dir(ltr){width:20px} div:dir(rtl){width:30px}</style>\
         <div></div><div dir=rtl></div><section dir=rtl><div></div><div dir=ltr></div><div dir=bogus></div></section>",
    );
    assert_eq!(w, [20.0, 30.0, 30.0, 20.0, 30.0]);
}

#[test]
fn dir_auto_takes_the_first_strong_character() {
    let w = widths(
        "dir_auto",
        "<style>div{width:10px} div:dir(rtl){width:30px}</style>\
         <div dir=auto>123 \u{5d0}\u{5d1}</div><div dir=auto>abc \u{5d0}</div><div dir=auto>123</div>\
         <div dir=auto><span dir=ltr>abc</span><b>\u{5d0}</b></div>",
    );
    assert_eq!(w, [30.0, 10.0, 10.0, 30.0]);
}

#[test]
fn dir_is_not_the_css_direction() {
    let w = widths(
        "dir_css_direction",
        "<style>div{width:10px} div:dir(rtl){width:30px} .r{direction:rtl}</style><div class=r></div>",
    );
    assert_eq!(w, [10.0]);
}

#[test]
fn an_invalid_dir_argument_drops_the_rule() {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join("lang_dir__dir_invalid.html");
    std::fs::write(&input, "<style>div{width:10px} div:dir(up){width:30px}</style><div></div>").unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-system-fonts"])
        .arg(&input)
        .arg(dir.join("lang_dir__dir_invalid.pdf"))
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("Could not parse CSS rule"));
}
