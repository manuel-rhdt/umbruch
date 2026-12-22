//! PDF 2.0: the version, and the MathML of formulas as associated files.

use crate::common;

use assert_cmd::prelude::*;

const DOCUMENT: &str = "<!doctype html><html lang=en><title>T</title><meta name=author content=A><meta name=date content=2024-03-05>\
     <p>text <math><mfrac><mi>a</mi><mn>2</mn></mfrac></math> and <math><msqrt><mi>π</mi></msqrt></math>\
     and again <math><mfrac><mi>a</mi><mn>2</mn></mfrac></math></p><p hidden><math><mi>hidden</mi></math></p>";

fn render(name: &str, args: &[&str]) -> (String, String) {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    let output = dir.join(format!("{name}.pdf"));
    std::fs::write(&input, DOCUMENT).unwrap();
    common::umbruch().unwrap().env("SOURCE_DATE_EPOCH", "1709649007").args(args).arg("--no-compression").arg(&input).arg(&output).assert().success();
    let file = std::fs::read(output).unwrap();
    let header = String::from_utf8_lossy(&file[..8]).into_owned();
    (header, String::from_utf8_lossy(&common::expand_object_streams(&file)).into_owned())
}

/// The objects of the (uncompressed) file by number, those in object streams included.
fn objects(pdf: &str) -> std::collections::BTreeMap<u32, &str> {
    let mut objects = std::collections::BTreeMap::new();
    for part in pdf.split("endobj") {
        let Some((head, body)) = part.split_once(" 0 obj") else { continue };
        let digits = head.len() - head.bytes().rev().take_while(u8::is_ascii_digit).count();
        objects.insert(head[digits..].parse().unwrap(), body);
        if body.contains("/Type /ObjStm") {
            // pairs of a number and an offset, then the objects
            let first = body.split_once("/First ").unwrap().1.split_whitespace().next().unwrap();
            let data = body.split_once("stream\n").unwrap().1;
            let (index, data) = data.split_at(first.parse().unwrap());
            let index: Vec<usize> = index.split_whitespace().map(|n| n.parse().unwrap()).collect();
            for (i, pair) in index.chunks(2).enumerate() {
                let end = index.get(2 * i + 3).copied().unwrap_or(data.find("endstream").unwrap());
                objects.insert(pair[0] as u32, &data[pair[1]..end]);
            }
        }
    }
    objects
}

/// The number of the object that is referred to after `key`, maybe in an array.
fn reference(object: &str, key: &str) -> u32 {
    let value = object.split_once(key).unwrap_or_else(|| panic!("no {key} in {object}")).1;
    value.trim_start_matches([' ', '[']).split(' ').next().unwrap().parse().unwrap()
}

#[test]
fn the_mathml_is_associated_with_the_formula() {
    let (header, pdf) = render("formulas", &["--pdf-version", "2.0"]);
    assert_eq!(header, "%PDF-2.0");
    let objects = objects(&pdf);
    let formulas: Vec<&str> = objects.values().copied().filter(|object| object.contains("/S /Formula") && !object.contains("/Type /ObjStm")).collect();
    assert_eq!(formulas.len(), 3);
    let files: Vec<u32> = formulas.iter().map(|formula| reference(formula, "/AF ")).collect();
    // equal formulas share the file
    assert_eq!(files[0], files[2]);
    assert_ne!(files[0], files[1]);
    for (file, name, mathml) in [
        (files[0], "formula-001.mml", "<mfrac><mi>a</mi><mn>2</mn></mfrac>"),
        (files[1], "formula-002.mml", "<msqrt><mi>π</mi></msqrt>"),
    ] {
        let spec = objects[&file];
        assert!(spec.contains("/AFRelationship /Supplement"), "{spec}");
        assert!(spec.contains(&format!("/UF ({name})")), "{spec}");
        let stream = objects[&reference(spec, "/EF << /F ")];
        assert!(stream.contains("/Subtype /application#2Fmathml+xml"), "{stream}");
        assert!(stream.contains("/ModDate (D:20240305"), "{stream}");
        assert!(stream.contains(&format!("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">{mathml}</math>")), "{stream}");
    }
    // the text and the content stay
    assert!(formulas.iter().all(|formula| formula.contains("/Alt ") && formula.contains("/K [ ")));
    // a formula that is not displayed is not in the file
    assert_eq!(pdf.matches("/Type /EmbeddedFile").count(), 2);
    assert!(!pdf.contains("hidden"));
}

#[test]
fn pdf_2_does_not_claim_pdfua_and_has_only_dates_in_the_information_dictionary() {
    let (_, pdf) = render("metadata", &["--pdf-version", "2.0"]);
    assert!(!pdf.contains("pdfuaid:part"));
    assert!(!pdf.contains("/Author") && !pdf.contains("/Producer"));
    assert!(pdf.contains("/CreationDate"));
    assert!(pdf.contains("<dc:creator>"));
}

#[test]
fn other_files_have_no_associated_files() {
    for (name, args) in [
        ("default", &[][..]),
        ("explicit", &["--pdf-version", "1.7"]),
        ("pdfa3", &["--pdfa", "3a"]),
        ("untagged", &["--pdf-version", "2.0", "--no-tags"]),
    ] {
        let (header, pdf) = render(name, args);
        assert_eq!(header, if name == "untagged" { "%PDF-2.0" } else { "%PDF-1.7" });
        assert!(!pdf.contains("/AF") && !pdf.contains("/EmbeddedFile"), "{name}");
    }
}

#[test]
fn bad_versions_and_combinations_are_refused() {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join("refused.html");
    let output = dir.join("refused.pdf");
    std::fs::write(&input, DOCUMENT).unwrap();
    for args in [&["--pdf-version", "1.4"][..], &["--pdf-version", "2.0", "--pdfa", "2b"], &["--pdfa", "4"], &["--pdfa", "4f"]] {
        common::umbruch().unwrap().args(args).arg(&input).arg(&output).assert().failure();
        assert!(!output.exists());
    }
}
