//! The generic families of `font-family`: the fonts that they stand for, and that these are the
//! built-in ones whatever the document defines.

use crate::font_face::{embedded, work_dir};

#[test]
fn the_fonts_of_the_user_interface_are_the_built_in_ones() {
    let dir = work_dir("system_ui");
    // the lists of Bootstrap, GitHub and others; the next family that exists is another one
    for list in [
        "system-ui, Courier",
        "SYSTEM-UI, Courier",
        "-apple-system, BlinkMacSystemFont, Courier",
        "BlinkMacSystemFont, Courier",
        "ui-sans-serif, Courier",
        "ui-rounded, Courier",
    ] {
        let html = format!("<p style='font-family: {list}'>Hello</p>");
        assert_eq!(embedded(&dir, &html), ["TeXGyreHeros-Regular"], "{list}");
    }
    assert_eq!(embedded(&dir, "<p style='font-family: ui-serif, Courier'>Hello</p>"), ["TeXGyreTermes-Regular"]);
    assert_eq!(embedded(&dir, "<p style='font: 12px ui-monospace, Courier'>Hello</p>"), ["SourceCodePro-Regular"]);
    // in quotes it is the name of a family, which does not exist
    assert_eq!(embedded(&dir, "<p style='font-family: \"system-ui\", Courier'>Hello</p>"), ["TeXGyreCursor-Regular"]);
    let svg = "<svg width=99 height=20><text y=15 font-family='system-ui, Courier'>Hello</text></svg>";
    assert_eq!(embedded(&dir, svg), ["TeXGyreHeros-Regular"]);
}

/// Code lines up: there are no ligatures, and what the font lacks comes from fonts of its width.
#[test]
fn monospace_text() {
    let dir = work_dir("monospace");
    assert_eq!(embedded(&dir, "<pre>def fit(α): │ └── Привет</pre>"), ["SourceCodePro-Regular"]);
    assert_eq!(embedded(&dir, "<pre><b>fit</b></pre>"), ["SourceCodePro-Bold"]);
    // (the italics have no Greek)
    assert_eq!(embedded(&dir, "<pre><i># χ² fit</i></pre>"), ["SourceCodePro-It", "TeXGyreCursor-Italic"]);
    assert_eq!(embedded(&dir, "<pre style='font-family: Courier New'>fit</pre>"), ["TeXGyreCursor-Regular"]);
}

#[test]
fn formulas_are_set_in_the_generic_family_math() {
    let dir = work_dir("math");
    let formula = "<math><mi>x</mi><mo>+</mo><mn>1</mn></math>";
    assert_eq!(embedded(&dir, formula), ["STIXTwoMath-Regular"]);
    // the font of the text around it does not matter, and a font without a MATH table is skipped
    assert_eq!(embedded(&dir, &format!("<div style='font-family: \"Latin Modern Math\"'>{formula}</div>")), ["STIXTwoMath-Regular"]);
    assert_eq!(embedded(&dir, &format!("<style>math {{ font-family: Times }}</style>{formula}")), ["STIXTwoMath-Regular"]);
    assert_eq!(
        embedded(&dir, &format!("<style>math {{ font-family: \"Latin Modern Math\", math }}</style>{formula}")),
        ["LatinModernMath-Regular"]
    );
    // text can ask for it too
    assert_eq!(embedded(&dir, "<p style='font-family: math'>x</p>"), ["STIXTwoMath-Regular"]);
}

#[test]
fn a_document_cannot_redefine_a_generic_family() {
    let dir = work_dir("redefined");
    let html = r#"<style>
            @font-face { font-family: "TeX Gyre Heros"; src: url(Ahem.ttf); }
            @font-face { font-family: "STIX Two Math"; src: url(Ahem.ttf); }
        </style>
        <p style="font-family: sans-serif">Hello <math><mi>x</mi></math>"#;
    assert_eq!(embedded(&dir, html), ["STIXTwoMath-Regular", "TeXGyreHeros-Regular"]);
    // the name is the family of the document
    let html = html.replace("sans-serif", "'TeX Gyre Heros'").replace("<math><mi>x</mi></math>", "");
    assert_eq!(embedded(&dir, &html), ["Ahem"]);
}
