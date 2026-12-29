//! Backgrounds of pages: `@page { background }` and the canvas (the background of the root
//! element or of the body), which are painted over the whole page.

use crate::common;

fn render(name: &str, html: &str) -> String {
    render_with_log(name, html).0
}

fn render_with_log(name: &str, html: &str) -> (String, String) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("page_backgrounds__{}.html", name));
    let output = dir.join(format!("page_backgrounds__{}.pdf", name));
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-compression", "--no-system-fonts"])
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{log}");
    (String::from_utf8_lossy(&std::fs::read(output).unwrap()).into_owned(), log)
}

/// The colours (`rg`) of the rectangles that cover the 300pt x 200pt page, in stream order.
fn page_fills(pdf: &str) -> Vec<String> {
    let mut fills = vec![];
    for (end, _) in pdf.match_indices(" 0 0 300 200.02 re f") {
        // the colour operands in front of `rg`
        let head = &pdf[..end];
        let rg = head.rfind(" rg").unwrap();
        let operands: Vec<&str> = head[..rg].split_whitespace().rev().take(3).collect();
        fills.push(format!("{} {} {}", operands[2], operands[1], operands[0]));
    }
    fills
}

const PAGE: &str = "@page { size: 300pt 200pt; margin: 20pt; }";

#[test]
fn a_page_rule_paints_the_whole_page() {
    let pdf = render(
        "page_rule",
        &format!("<style>{PAGE} @page {{ background: #102030; }} p {{ margin: 0; }}</style><p>text</p>"),
    );
    assert_eq!(page_fills(&pdf), ["0.062745 0.12549 0.188235"]);
}

#[test]
fn a_page_background_can_use_a_root_variable_without_a_warning() {
    let (pdf, log) = render_with_log(
        "root_variable",
        &format!("<!doctype html><html lang=en><title>Page</title><style>{PAGE}
             :root {{ --bg: #00abcc }} @page {{ background-color: var(--bg) }}</style><p>text</p>"),
    );
    assert_eq!(page_fills(&pdf), ["0 0.670588 0.8"]);
    assert!(log.is_empty(), "{log}");
}

#[test]
fn a_root_variable_can_depend_on_the_page_size() {
    // The media query only matches once the page width is known (20em at 20px is 300pt).
    let (pdf, log) = render_with_log(
        "root_media",
        "<!doctype html><html lang=en><title>Page</title><style>
             @media (width: 300pt) { :root { --bg: #00abcc } }
             @page { --fs: 20px; font-size: var(--fs); size: 20em 200pt; margin: 20pt; background-color: var(--bg) }
         </style><p>text</p>",
    );
    assert_eq!(page_fills(&pdf), ["0 0.670588 0.8"]);
    assert!(log.is_empty(), "{log}");
}

#[test]
fn missing_and_cyclic_variables_invalidate_the_page_background_and_warn() {
    for (name, root) in [("missing", ""), ("cycle", "--bg: var(--other); --other: var(--bg)")] {
        let (pdf, log) = render_with_log(
            name,
            &format!("<style>{PAGE} :root {{ {root} }}
                 @page {{ background-color: red; background-color: var(--bg) }}</style><p>text</p>"),
        );
        assert!(page_fills(&pdf).is_empty());
        assert!(log.contains("Invalid `background-color: var(--bg)`"), "{log}");
    }
}

#[test]
fn a_named_page_has_its_own_background() {
    let pdf = render(
        "named",
        &format!(
            "<style>{PAGE} @page {{ background: #102030; }} @page tint {{ background: #304050; }}
             .tint {{ page: tint; }} p {{ margin: 0; }}</style>
             <p>one</p><div class=\"tint\"><p>two</p></div>"
        ),
    );
    assert_eq!(page_fills(&pdf), ["0.062745 0.12549 0.188235", "0.188235 0.25098 0.313725"]);
}

#[test]
fn the_background_of_the_body_is_the_background_of_the_canvas() {
    let pdf = render(
        "body",
        &format!("<style>{PAGE} body {{ background: #ffeecc; margin: 0; }} p {{ margin: 0; }}</style><p>text</p><p style=\"break-before: page\">more</p>"),
    );
    // one rectangle for every page, and none in the box of the body
    assert_eq!(page_fills(&pdf), ["1 0.933333 0.8", "1 0.933333 0.8"]);
    assert_eq!(pdf.matches("1 0.933333 0.8 rg").count(), 2, "the body is not painted again");
}

#[test]
fn the_root_element_wins_over_the_body_and_the_body_keeps_its_own_background() {
    let pdf = render(
        "html",
        &format!("<style>{PAGE} html {{ background: #102030; }} body {{ background: #ffeecc; }}</style><p>text</p>"),
    );
    assert_eq!(page_fills(&pdf), ["0.062745 0.12549 0.188235"]);
    // the background of the body is painted in the box of the body
    assert_eq!(pdf.matches("1 0.933333 0.8 rg").count(), 1);
}

#[test]
fn the_canvas_is_painted_over_the_background_of_the_page() {
    let paint = |name, canvas| render(
        name,
        &format!("<style>{PAGE} @page {{ background: #102030; }} body {{ background: {canvas}; }}</style><p>text</p>"),
    );
    let translucent = paint("translucent_canvas", "#ffeecc80");
    assert_eq!(page_fills(&translucent), ["0.062745 0.12549 0.188235", "1 0.933333 0.8"]);

    let opaque = paint("opaque_canvas", "#ffeecc");
    assert_eq!(page_fills(&opaque), ["1 0.933333 0.8"]);
}

#[test]
fn a_gradient_covers_the_page() {
    let pdf = render(
        "gradient",
        &format!("<style>{PAGE} @page {{ background: linear-gradient(#f00, #00f); }}</style><p>text</p>"),
    );
    // painted with the `sh` operator, over the clip of the page
    assert!(pdf.contains(" sh "), "the gradient is painted as a shading");
    assert!(pdf.contains("0 200.02 m 300 200.02 l 300 0 l 0 0 l h W n"), "and clipped to the page");
}

#[test]
fn a_document_without_backgrounds_paints_nothing() {
    let pdf = render("none", &format!("<style>{PAGE}</style><p>text</p>"));
    assert!(page_fills(&pdf).is_empty());
}
