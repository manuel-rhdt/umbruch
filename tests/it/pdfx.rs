//! `--pdfx 4`: files for a print shop. Nothing that is free validates PDF/X, so the tests look for what the standard
//! wants of a file.

use crate::cmyk::{directory, PROFILE};
use crate::common;

use std::path::PathBuf;
use std::process::Output;

fn run(name: &str, input: &str, html: &str, args: &[&str]) -> (Output, PathBuf) {
    let dir = directory(&format!("pdfx_{name}"));
    let (input, output) = (dir.join(input), dir.join("out.pdf"));
    let _ = std::fs::remove_file(&output);
    std::fs::write(&input, html).unwrap();
    let result = common::umbruch().unwrap().args(["--no-compression", "--no-system-fonts", "--pdfx", "4"]).args(args).arg(&input).arg(&output).output().unwrap();
    (result, output)
}

fn render(name: &str, input: &str, html: &str) -> String {
    let (result, output) = run(name, input, html, &[]);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned()
}

fn document(content: &str) -> String {
    format!("<!doctype html><html lang=en><title>Flyer</title>{PROFILE}{content}")
}

#[test]
fn the_file_is_identified_and_has_nothing_that_is_not_printed() {
    let html = document(
        "<style>@page { size: 300pt 400pt; margin: 9pt; bleed: 9pt }</style><h1 id=a>One</h1><p><a href=https://example.org>out</a> <a href=#b>in</a></p>
         <p style='opacity: .5'>faint</p><img alt=a src=press.jpg><h1 id=b style='break-before: page'>Two</h1>",
    );
    let pdf = render("identified", "index.html", &html);
    assert!(pdf.starts_with("%PDF-1.6"), "{}", &pdf[..9]);
    for (count, text) in [
        (1, "<pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion>"),
        (1, "/S /GTS_PDFX"),
        (1, "/Trapped /False"),
        (1, "<pdf:Trapped>False</pdf:Trapped>"),
        (1, "/Title (Flyer)"),
        (1, "/CreationDate (D:20240305143007Z)"),
        (1, "/ModDate (D:20240305143007Z)"),
        (1, "<xmp:CreateDate>2024-03-05T14:30:07Z</xmp:CreateDate>"),
        (1, "<xmp:ModifyDate>2024-03-05T14:30:07Z</xmp:ModifyDate>"),
        (1, "<xmp:MetadataDate>2024-03-05T14:30:07Z</xmp:MetadataDate>"),
        (1, "<xmpMM:DocumentID>uuid:"),
        (1, "<xmpMM:VersionID>1<"),
        (1, "<xmpMM:RenditionClass>default<"),
        (2, "/TrimBox ["),
        (2, "/BleedBox ["),
        // the bookmarks stay, because they have destinations and no actions
        (2, "/Dest ["),
        (0, "/Annot"),
        (0, "/S /URI"),
        (0, "/S /GoTo"),
        (0, "/StructTreeRoot"),
        (0, "/EmbeddedFile"),
        (0, "/CS /DeviceRGB"),
        (0, "<pdfuaid:part>"),
    ] {
        assert_eq!(pdf.matches(text).count(), count, "{text}");
    }
    // the same document is the same file, and another one has another identifier
    assert_eq!(pdf, render("identified", "index.html", &html));
    let id = |pdf: &str| pdf.split("<xmpMM:DocumentID>").nth(1).unwrap().split('<').next().unwrap().to_owned();
    assert_ne!(id(&pdf), id(&render("identified", "index.html", &html.replace("Two", "Six"))));
}

#[test]
fn a_document_that_cannot_be_pdfx_is_an_error_that_says_why() {
    let error = |name: &str, html: &str, args: &[&str]| {
        let (result, output) = run(name, "index.html", html, args);
        assert!(!result.status.success() && !output.exists(), "{name}");
        String::from_utf8_lossy(&result.stderr).into_owned()
    };
    let bare = error("bare", "<p>x", &[]);
    for reason in ["PDF/X-4", "@color-profile device-cmyk", "`<title>`"] {
        assert!(bare.contains(reason), "{reason}: {bare}");
    }
    let one = error("no_title", &format!("{PROFILE}<p>x"), &[]);
    assert!(one.contains("`<title>`") && !one.contains("@color-profile"), "{one}");
    // the date is that of the clock, unless there is one that cannot be read
    let dir = directory("pdfx_date");
    let (input, output) = (dir.join("index.html"), dir.join("out.pdf"));
    std::fs::write(&input, document("<p>x")).unwrap();
    let mut command = common::umbruch().unwrap();
    command.args(["--pdfx", "4"]).arg(&input).arg(&output);
    let result = command.env("SOURCE_DATE_EPOCH", "today").output().unwrap();
    assert!(!result.status.success() && String::from_utf8_lossy(&result.stderr).contains("a file without a date (`SOURCE_DATE_EPOCH`"));
    assert!(command.env_remove("SOURCE_DATE_EPOCH").output().unwrap().status.success());
    for args in [&["--pdfa", "2b"][..], &["--pdfua", "2"], &["--pdf-version", "2.0"], &["--pdf-version", "1.7"]] {
        assert!(error("conflicts", &document("x"), args).contains("cannot be used with"), "{args:?}");
    }
}

#[test]
fn a_drawing_has_its_own_title() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='90' height='90'><title>A  poster</title><style>@color-profile device-cmyk { src: url(press.icc) }</style><g><title>Not this</title><path d='M0 0h9v9z'/></g></svg>";
    assert!(render("svg", "index.svg", svg).contains("/Title (A poster)"));
}
