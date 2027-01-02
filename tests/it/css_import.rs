//! `@import`: which style sheets are read, in which order their rules apply, and what the URLs in
//! them are relative to.

use crate::common;
use std::path::Path;

struct Run {
    log: String,
    pdf: String,
}

/// Renders `<p>hello</p>` with `head` in `<tmp>/<name>/root/`, where the `files` (paths relative to
/// that directory) are.
fn render(name: &str, files: &[(&str, &str)], head: &str) -> Run {
    let top = common::tmp_dir(module_path!()).join(name);
    let _ = std::fs::remove_dir_all(&top);
    let root = top.join("root");
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("doc.html", &format!("<!DOCTYPE html><html lang=en><title>t</title>{head}<p>hello</p>"));
    for (path, text) in files {
        write(path, text);
    }
    render_in(&root)
}

fn render_in(root: &Path) -> Run {
    let output = common::umbruch()
        .unwrap()
        .env_remove("RUST_LOG")
        .args(["--no-compression", "doc.html", "doc.pdf"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    Run {
        log: String::from_utf8_lossy(&output.stderr).into_owned(),
        pdf: String::from_utf8_lossy(&std::fs::read(root.join("doc.pdf")).unwrap()).into_owned(),
    }
}

const RED: &str = "1 0 0 rg";
const BLUE: &str = "0 0 1 rg";
const P_RED: &str = "p { color: #ff0000 }";
const P_BLUE: &str = "p { color: #0000ff }";

#[track_caller]
fn assert_color(run: &Run, color: &str) {
    for other in [RED, BLUE] {
        assert_eq!(run.pdf.contains(other), other == color, "{other}: {}", run.log);
    }
}

#[test]
fn a_style_element_and_a_linked_style_sheet_import_others() {
    for (index, import) in ["@import url(a.css);", "@import 'a.css';", "@IMPORT url(\"a.css\")"].iter().enumerate() {
        let files = [("a.css", P_BLUE), ("main.css", *import)];
        for (from, head) in [("style", format!("<style>{import}</style>")), ("link", "<link rel=stylesheet href=main.css>".into())] {
            let run = render(&format!("{from}_{index}"), &files, &head);
            assert_color(&run, BLUE);
            assert!(run.log.is_empty(), "{}", run.log);
        }
    }
}

#[test]
fn the_rules_of_an_import_come_before_the_ones_of_the_style_sheet_and_of_later_imports() {
    let files = [("red.css", P_RED), ("blue.css", P_BLUE)];
    assert_color(&render("own_rules", &files, &format!("<style>@import 'red.css'; {P_BLUE}</style>")), BLUE);
    assert_color(&render("two", &files, "<style>@import 'red.css'; @import 'blue.css';</style>"), BLUE);
    // the same file again counts again
    assert_color(&render("again", &files, "<style>@import 'blue.css'; @import 'red.css'; @import 'blue.css';</style>"), BLUE);
    // (it is the order of the rules that does it, not of the files: specificity still wins)
    let files = [("id.css", "html p { color: #0000ff }")];
    assert_color(&render("specificity", &files, &format!("<style>@import 'id.css'; {P_RED}</style>")), BLUE);
}

#[test]
fn urls_are_relative_to_the_style_sheet_that_they_are_in() {
    let image = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9" fill="blue"/></svg>"#;
    let files = [
        ("css/main.css", "@import 'parts/a.css';"),
        ("css/parts/a.css", "@import '../b.css';"),
        ("css/b.css", "p { background: url(../images/blue.svg) }"),
        ("images/blue.svg", image),
    ];
    for (name, head) in [("nested_link", "<link rel=stylesheet href=css/main.css>"), ("nested_style", "<style>@import 'css/main.css';</style>")] {
        let run = render(name, &files, head);
        assert_color(&run, BLUE);
        assert!(run.log.is_empty(), "{}", run.log);
    }
}

#[test]
fn an_import_for_other_media_is_not_read() {
    let files = [("red.css", P_RED), ("blue.css", P_BLUE)];
    // (a file that is not there is not even looked for)
    let css = "@import 'blue.css' print and (min-width: 10px); @import 'red.css' screen; \
               @import 'red.css' (min-width: 100in); @import 'nothing.css' screen; @import 'red.css' (;";
    let run = render("media", &files, &format!("<style>{css}</style>"));
    assert_color(&run, BLUE);
    assert!(!run.log.contains("nothing.css"), "{}", run.log);
}

#[test]
fn the_media_queries_of_an_import_see_the_size_that_it_sets_for_the_page() {
    let files = [("page.css", "@page { size: 300px 400px }"), ("red.css", P_RED), ("blue.css", P_BLUE)];
    let css = "@import 'page.css'; @import 'blue.css' (width: 300px); @import 'red.css' (width > 300px);";
    assert_color(&render("page_size", &files, &format!("<style>{css}</style>")), BLUE);
}

#[test]
fn an_import_after_another_rule_is_ignored_and_reported() {
    let files = [("red.css", P_RED)];
    for (name, css) in [
        ("after_style", "b { color: green } @import 'red.css';"),
        ("after_page", "@page { margin: 1cm } @import 'red.css';"),
        ("after_unsupported", "@supports (color: red) { } @import 'red.css';"),
        ("in_media", "@media print { @import 'red.css'; }"),
        ("in_rule", "p { @import 'red.css'; }"),
    ] {
        let run = render(name, &files, &format!("<style>{css} {P_BLUE}</style>"));
        assert_color(&run, BLUE);
        assert!(run.log.contains("ignoring the rule `@import 'red.css'`"), "{name}: {}", run.log);
        assert!(run.log.contains("must come before all the other rules"), "{name}: {}", run.log);
    }
}

#[test]
fn what_may_come_before_an_import() {
    let files = [("blue.css", P_BLUE)];
    // a rule that is not valid does not count, like `@charset` and the names of layers
    for (name, css) in [("charset", "@charset \"utf-8\";"), ("layers", "@layer a, b;"), ("unknown", "@unknown { }"), ("selector", "p:::x { }")] {
        assert_color(&render(name, &files, &format!("<style>{css} @import 'blue.css';</style>")), BLUE);
    }
}

#[test]
fn an_import_that_is_not_valid_or_not_supported_is_reported() {
    let files = [("red.css", P_RED)];
    for (name, import, why) in [
        ("layer", "@import 'red.css' layer", "`layer` and `supports()` are not supported in `@import`"),
        ("named_layer", "@import 'red.css' layer(x) print", "`layer` and `supports()` are not supported in `@import`"),
        ("supports", "@import 'red.css' supports(color: red)", "`layer` and `supports()` are not supported in `@import`"),
        ("no_url", "@import red", "is a URL or a string"),
    ] {
        let run = render(name, &files, &format!("<style>{import}; {P_BLUE}</style>"));
        assert_color(&run, BLUE);
        assert!(run.log.contains(&format!("ignoring the rule `{import}`: ")) && run.log.contains(why), "{name}: {}", run.log);
    }
    let run = render("block", &files, &format!("<style>@import 'red.css' {{ }} {P_BLUE}</style>"));
    assert_color(&run, BLUE);
    assert!(run.log.contains("is a URL or a string"), "{}", run.log);
}

#[test]
fn style_sheets_that_import_each_other_are_read_once() {
    let files = [
        ("a.css", "@import 'b.css'; p { color: #0000ff }"),
        ("b.css", "@import 'sub/../a.css'; @import 'b.css'; p { color: #ff0000 }"),
        ("sub/x.css", ""),
    ];
    for (name, head) in [("cycle_link", "<link rel=stylesheet href=a.css>"), ("cycle_style", "<style>@import 'a.css';</style>")] {
        let run = render(name, &files, head);
        assert_color(&run, BLUE);
        assert_eq!(run.log.matches("it imports itself").count(), 2, "{}", run.log);
    }
}

#[test]
fn imports_that_multiply_or_are_nested_without_end_stop() {
    // every file imports the next one twice: 2^20 style sheets
    let names: Vec<(String, String)> =
        (0..20).map(|i| (format!("{i}.css"), format!("@import '{0}.css'; @import '{0}.css';", i + 1))).collect();
    let mut files: Vec<(&str, &str)> = names.iter().map(|(name, css)| (&**name, &**css)).collect();
    files.push(("20.css", P_RED));
    let run = render("many", &files, &format!("<style>@import '0.css'; {P_BLUE}</style>"));
    assert_color(&run, BLUE);
    assert!(run.log.contains("more than 1000 style sheets are imported"), "{}", run.log);

    let names: Vec<(String, String)> = (0..100).map(|i| (format!("{i}.css"), format!("@import '{}.css';", i + 1))).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|(name, css)| (&**name, &**css)).collect();
    let run = render("deep", &files, &format!("<style>@import '0.css'; {P_BLUE}</style>"));
    assert_color(&run, BLUE);
    assert!(run.log.contains("ignoring the style sheet `32.css`: it is imported more than 32 levels deep"), "{}", run.log);
}

#[test]
fn an_import_reads_only_what_is_in_the_directory_of_the_document() {
    let top = common::tmp_dir(module_path!()).join("confined");
    let absolute = top.join("outside.css").to_string_lossy().replace('\\', "/");
    let css = format!("@import '../outside.css'; @import '{absolute}';");
    let files = [("../outside.css", P_RED), ("css/main.css", "@import '../../outside.css'; @import '../fine.css';"), ("fine.css", P_BLUE)];
    let run = render("confined", &files, &format!("<style>{css}</style><link rel=stylesheet href=css/main.css>"));
    assert_color(&run, BLUE);
    assert_eq!(run.log.matches("outside of the directory of the document").count(), 3, "{}", run.log);
}

#[test]
fn a_reference_to_the_network_says_that_nothing_is_downloaded() {
    let run = render("network", &[], "<style>@import url(https://example.com/css?family=Inter);</style>");
    assert!(run.log.contains("error: ignoring the style sheet `https://example.com/css?family=Inter`"), "{}", run.log);
    assert!(run.log.contains("never downloads anything"), "{}", run.log);
}

#[test]
fn a_byte_order_mark_is_not_part_of_the_first_rule() {
    let bom = format!("\u{feff}{P_BLUE}");
    let files = [("bom.css", &*bom), ("bom_import.css", "\u{feff}@import 'bom.css';")];
    assert_color(&render("bom", &files, "<link rel=stylesheet href=bom_import.css>"), BLUE);
}
