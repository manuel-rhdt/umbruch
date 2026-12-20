//! What the command line says about the parts of a document that are left out: an image that is
//! not found, a reference to the network, a declaration that is dropped. The author reads these
//! on standard error, with no setting of the log.

use crate::common;

/// Renders `html` as a file in a directory of its own and returns what the command wrote to
/// standard error. `RUST_LOG` is not set: the warnings must be there by default.
fn warnings(name: &str, html: &str) -> String {
    let dir = common::tmp_dir(module_path!()).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("in.html"), html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .env_remove("RUST_LOG")
        .arg(dir.join("in.html"))
        .arg(dir.join("out.pdf"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const HEAD: &str = "<!DOCTYPE html><html lang=\"en\"><head><title>t</title>";

#[test]
fn an_image_that_is_not_found_is_reported_by_default() {
    let log = warnings("missing", &format!("{HEAD}</head><body><img src=\"nothing.png\"></body></html>"));
    assert!(log.contains("error: cannot load the image `nothing.png`"), "{log}");
}

#[test]
fn an_image_outside_of_the_directory_or_that_is_a_directory_is_reported() {
    let log = warnings(
        "directory",
        &format!("{HEAD}</head><body><img src=\"../x.png\"><img src=\"/etc/passwd\"><img src=\".\"></body></html>"),
    );
    assert!(log.contains("`../x.png`: cannot read `../x.png`: it does not exist or is outside of the directory"), "{log}");
    assert!(log.contains("`/etc/passwd`"), "{log}");
    assert!(log.contains("`.`: cannot read `.`: it is not a file"), "{log}");
}

#[test]
fn a_reference_to_the_network_says_that_nothing_is_downloaded() {
    let log = warnings(
        "network",
        &format!(
            "{HEAD}<link rel=\"stylesheet\" href=\"https://example.com/a.css\">\
             <style>div {{ background: url(//example.com/b.png) }}</style></head>\
             <body><img src=\"http://example.com/c.png\"><img src=\"https://example.com/d.png\"><div>x</div></body></html>"
        ),
    );
    for url in ["https://example.com/a.css", "//example.com/b.png", "http://example.com/c.png", "https://example.com/d.png"] {
        let line = log.lines().find(|line| line.contains(url)).unwrap_or_else(|| panic!("{url}: {log}"));
        assert!(line.contains("never downloads anything from the network"), "{line}");
    }
}

#[test]
fn a_dropped_declaration_is_reported_with_its_rule() {
    let log = warnings(
        "declarations",
        &format!(
            "{HEAD}<style>p.note {{ colour: red; width: banana; margin: 1px }}</style></head>\
             <body><p class=\"note\" style=\"display: nonsense\">x</p></body></html>"
        ),
    );
    assert!(log.contains("ignoring the declaration `colour: red` in `p.note`: unknown property colour"), "{log}");
    assert!(log.contains("ignoring the declaration `width: banana` in `p.note`: the value is not valid"), "{log}");
    assert!(log.contains("ignoring the declaration `display: nonsense` in a `style` attribute"), "{log}");
    assert!(!log.contains("margin: 1px"), "{log}");
}

#[test]
fn an_unsupported_at_rule_is_reported_and_not_as_a_parse_error() {
    let log = warnings(
        "at_rules",
        &format!(
            "{HEAD}<style>@import url(other.css); @supports (display: grid) {{ p {{ color: red }} }} \
             @layer base {{ p {{ color: blue }} }}</style></head><body><p>x</p></body></html>"
        ),
    );
    assert!(log.contains("ignoring the rule `@import url(other.css)`"), "{log}");
    assert!(log.contains("ignoring the rule `@supports (display: grid)`"), "{log}");
    assert!(log.contains("ignoring the rule `@layer base`"), "{log}");
    assert!(!log.contains("ParseError") && !log.contains("Basic("), "{log}");
}

#[test]
fn an_image_without_a_usable_src_is_reported() {
    let log = warnings(
        "no_src",
        &format!("{HEAD}</head><body><img><img srcset=\"a.png 1x, b.png 2x\"></body></html>"),
    );
    assert!(log.contains("an <img> has no `src`"), "{log}");
    assert!(log.contains("`srcset` but no `src`"), "{log}");
}

#[test]
fn a_clean_document_has_no_warnings() {
    let log = warnings("clean", &format!("{HEAD}<style>p {{ color: red }}</style></head><body><p>x</p></body></html>"));
    assert!(log.trim().is_empty(), "{log}");
}

#[test]
fn a_resource_that_cannot_be_loaded_is_an_error_but_the_render_goes_on() {
    let log = warnings(
        "errors",
        &format!(
            "{HEAD}<link rel=\"stylesheet\" href=\"nothing.css\">\
             <style>@font-face {{ font-family: X; src: url(nothing.woff2) }} div {{ background: url(nothing.png) }} p {{ colour: red }}</style></head>\
             <body><img src=\"nothing.png\"><div>x</div><p>y</p></body></html>"
        ),
    );
    for what in ["ignoring the style sheet `nothing.css`", "@font-face \"X\": cannot read", "cannot load the image `nothing.png`"] {
        let line = log.lines().find(|line| line.contains(what)).unwrap_or_else(|| panic!("{what}: {log}"));
        assert!(line.starts_with("error: "), "{line}");
    }
    // a declaration that is dropped is only a warning
    assert!(log.lines().any(|line| line.starts_with("warning: ignoring the declaration `colour: red`")), "{log}");
}

#[test]
fn a_cross_reference_that_does_not_resolve_is_an_error_but_the_render_goes_on() {
    let log = warnings(
        "xref",
        &format!(
            "{HEAD}<style>a::after {{ content: target-counter(attr(href), page) target-text(attr(href)) }}</style></head>\
             <body><a href=\"#nope\">x</a><a>y</a><a href=\"#here\">z</a><p id=\"here\">t</p></body></html>"
        ),
    );
    assert!(log.contains("error: cannot resolve `target-counter()`: the document has no element with the id `nope`"), "{log}");
    assert!(log.contains("error: cannot resolve `target-text()`: the document has no element with the id `nope`"), "{log}");
    assert!(log.contains("error: cannot resolve `target-counter()`: the link is missing"), "{log}");
    assert!(!log.contains("`#here`") && !log.contains("id `here`"), "{log}");
    // each is reported once, not once for every layout
    assert_eq!(log.matches("id `nope`").count(), 2, "{log}");
}
