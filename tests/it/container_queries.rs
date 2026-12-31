//! `@container` with `style()` queries for custom properties.
use crate::common;
use serde_json::Value;

struct Rendered {
    /// The widths (in CSS pixels) of the `<div>` elements, in tree order.
    widths: Vec<f64>,
    /// The markers and text runs, in document order.
    text: Vec<String>,
    /// The lines of text as they are painted, with the calls of the footnotes.
    painted: Vec<String>,
    /// The PDF with uncompressed content streams.
    pdf: String,
    log: String,
}

fn render(name: &str, html: &str) -> Rendered {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    let output = dir.join(format!("{name}.pdf"));
    let layout = dir.join(format!("{name}.json"));
    std::fs::write(&input, format!("<!doctype html>{html}")).unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-compression", "--no-system-fonts", "--dump-layout"])
        .arg(&layout)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{log}");
    let dump: Value = serde_json::from_str(&std::fs::read_to_string(layout).unwrap()).unwrap();
    fn walk(node: &Value, widths: &mut Vec<f64>, text: &mut Vec<String>) {
        if node["tag"] == "div" {
            widths.push(node["border_box"]["width"].as_f64().unwrap());
        }
        for key in ["marker", "text"] {
            text.extend(node[key].as_str().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty()));
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, widths, text);
        }
    }
    let (mut widths, mut text) = (vec![], vec![]);
    walk(&dump["document"], &mut widths, &mut text);
    let painted = dump["paint"]["text"].as_array().into_iter().flatten().map(|paragraph| {
        paragraph["pieces"].as_array().unwrap().iter().filter_map(|piece| piece["text"].as_str()).collect()
    });
    let painted = painted.collect();
    let pdf = String::from_utf8_lossy(&std::fs::read(output).unwrap()).into_owned();
    Rendered { widths, text, painted, pdf, log }
}

/// The widths of the `<div>` elements of `body`, which are 10px wide unless a rule of `css` says
/// something else.
fn widths(name: &str, css: &str, body: &str) -> Vec<f64> {
    let rendered = render(name, &format!("<style>div {{ width: 10px }} {css}</style>{body}"));
    assert!(!rendered.log.contains("ignoring") && !rendered.log.contains("never matches"), "{}", rendered.log);
    rendered.widths
}

#[test]
fn a_rule_applies_in_a_container_with_the_value() {
    let w = widths(
        "value",
        ".a { --size: large } @container style(--size: large) { div { width: 20px } }",
        "<div class=a><div></div></div><div style='--size: small'><div></div></div><div style='--size:large'><div></div></div>",
    );
    // the container is an ancestor, and not the element itself
    assert_eq!(w, [10.0, 20.0, 10.0, 10.0, 10.0, 20.0]);
}

#[test]
fn the_properties_of_the_container_are_inherited() {
    let w = widths(
        "inherited",
        ":root { --draft: yes } @container style(--draft: yes) { div { width: 20px } }",
        "<div><div style='--draft: no'><div><div style='--draft: initial'><div></div></div></div></div></div>",
    );
    assert_eq!(w, [20.0, 20.0, 10.0, 10.0, 10.0]);
}

#[test]
fn a_query_can_be_nested_and_combined() {
    let css = ".a { --x: 1; --y: 2 } .b { --x: 1 } \
        .t { @container style(--x: 1) { width: 20px; &.u { width: 30px } } } \
        @container style(--x: 1) { @container not style(--y) { .t { width: 40px } } } \
        @media print { @container style(--x: 1) and style(--y: 2) { @media print { .v { width: 50px } } } } \
        @media screen { @container style(--x: 1) { .t { width: 60px } } } \
        @container style(--x: 2), style((--y: 2) and (not (--z))) { .w { width: 70px } }";
    let children = "<div class=t></div><div class='t u'></div><div class=v></div><div class=w></div>";
    let w = widths("nested", css, &format!("<div class=a>{children}</div><div class=b>{children}</div><div>{children}</div>"));
    assert_eq!(w[..5], [10.0, 20.0, 30.0, 50.0, 70.0]);
    // (the rule of the nested `@container` comes later, but `.t.u` is more specific)
    assert_eq!(w[5..10], [10.0, 40.0, 30.0, 10.0, 10.0]);
    assert_eq!(w[10..], [10.0, 10.0, 10.0, 10.0, 10.0]);
}

#[test]
fn the_cascade_is_the_one_of_the_rules_without_the_query() {
    let w = widths(
        "cascade",
        ".c { --x: 1 } #i { width: 20px } \
         @container style(--x: 1) { div { width: 30px; height: 1px !important } .d { width: 40px } #i { --w: 60px } } \
         .d { width: 50px } .e { width: var(--w) }",
        "<div class=c><div></div><div class=d></div><div id=i></div><div class=e id=i></div></div>",
    );
    assert_eq!(w[1..], [30.0, 50.0, 20.0, 20.0]);
}

/// Elements with equal parents and rules share their styles: the ones that match in one container
/// and not in the other must not.
#[test]
fn elements_in_other_containers_have_other_styles() {
    let w = widths(
        "shared",
        ".a { --x: 1; container-name: card } .b { --x: 2; container: other card / normal } section { --x: 3 } \
         @container card style(--x: 1) { div { width: 20px } } @container other { div { height: 1px; width: 30px } }",
        "<article class=a><section><div></div></section></article><article class=b><section><div></div></section></article>\
         <article class=b><article class=a><section><div></div></section></article></article>",
    );
    assert_eq!(w, [20.0, 30.0, 30.0]);
}

#[test]
fn a_name_selects_the_closest_container_that_has_it() {
    let css = ".page { container-name: page main; --x: 1 } .card { container-name: var(--name); --name: card; --x: 2 } \
        @container page style(--x: 1) { .t { width: 20px } } @container card style(--x: 1) { .t { width: 30px } } \
        @container main { .u { width: 40px } } @container Main { .u { width: 50px } } \
        @container none-such { .u { width: 60px } } @container not style(--x: 2) { .t { width: 70px } }";
    let w = widths("names", css, "<div class=page><div class=card><div class=t></div><div class=u></div></div></div>");
    assert_eq!(w, [10.0, 10.0, 20.0, 40.0]);
}

#[test]
fn the_root_element_has_no_container() {
    let r = render(
        "root",
        "<style>:root { --x: 1; container-name: r } \
         @container not style(--y) { :root { --z: 1 } } @container style(--z) { div { width: 20px } } \
         @container r { body { --b: 1 } } @container style(--b: 1) { div { height: 5px; width: 30px } }</style>\
         <body><div></div>",
    );
    assert_eq!(r.widths, [30.0], "{}", r.log);
}

#[test]
fn a_pseudo_element_is_in_the_container_of_its_element() {
    let r = render(
        "pseudo",
        "<style>.a { --x: 1 } @container style(--x: 1) { p::before { content: 'before' } p::after { content: 'after' } \
         li::marker { content: 'marker' } } \
         .g::before { content: 'text'; display: list-item; --m: 1 } @container style(--m: 1) { p::before::marker { content: 'nested' } }\
         </style><p class=a>one</p><p>two</p><ul><li class=a>three</li></ul><p class=g></p>",
    );
    assert_eq!(r.text, ["before", "one", "after", "two", "marker", "three", "nested", "text"], "{}", r.log);
}

#[test]
fn the_call_of_a_footnote_is_in_the_container_of_the_note() {
    let r = render(
        "footnote",
        "<style>.note { float: footnote } .note::footnote-call { content: 'old' } \
         .a { --x: 1 } @container style(--x: 1) { .note::footnote-call { content: 'call' } .note::footnote-marker { content: 'mark' } }\
         </style><p>text<span class='note a'>note</span></p>",
    );
    assert_eq!(r.painted, ["textcall", "marknote"], "{}", r.log);
}

/// The elements in an `<svg>` see the custom properties of the `<svg>`, also the ones of an `<svg>`
/// that comes later in the document.
#[test]
fn the_elements_of_an_svg_have_containers() {
    let r = render(
        "svg",
        "<style>rect { fill: #111111 } .dark { --theme: dark } \
         @container style(--theme: dark) { rect { fill: #cc0000 } svg { width: 40px } } \
         @container page { circle { fill: #00cc00 } } .page { container-name: page }</style>\
         <svg width=20 height=20><rect width=5 height=5 /><use href='#later'/></svg>\
         <section class=dark><svg width=20 height=20><g><rect width=5 height=5 /></g></svg></section>\
         <section class=page><svg style='display: none'><symbol id=later><circle r=5 /></symbol></svg></section>",
    );
    for color in ["0.066667 0.066667 0.066667 rg", "0.8 0 0 rg", "0 0.8 0 rg"] {
        assert_eq!(r.pdf.matches(color).count(), 1, "{color}\n{}", r.log);
    }
}

#[test]
fn what_is_not_supported_is_reported_and_does_not_apply() {
    let r = render(
        "unsupported",
        "<style>div { width: 10px } body { container: page / inline-size; --x: 1 } \
         @container (width > 1px) { div { width: 20px } } \
         @container page not (width > 1px) { div { width: 30px } } \
         @container (width > 1px), style(--x: 1) { div { height: 1px; width: 40px } } \
         @container style(--x: 1) and { div { width: 50px } } \
         @container style(--x: 1) { @page { size: 100px 100px } }</style><div></div>",
    );
    assert_eq!(r.widths, [40.0]);
    for message in [
        "the condition `(width > 1px)` of `@container` never matches",
        "the condition `page not (width > 1px)` of `@container` never matches",
        "ignoring the rule `@container style(--x: 1) and`: the condition is not valid",
        "ignoring an `@page` rule in `@container`",
        "`container-type` is not supported yet",
    ] {
        assert!(r.log.contains(message), "{message}\n{}", r.log);
    }
    assert!(!r.pdf.contains("[0 0 75 75]"), "{}", r.pdf);
}
