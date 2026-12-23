//! PDF 2.0: the version, the MathML of formulas as associated files, and structure destinations.

use crate::common;

use assert_cmd::prelude::*;

const DOCUMENT: &str = "<!doctype html><html lang=en><title>T</title><meta name=author content=A><meta name=date content=2024-03-05>\
     <p>text <math><mfrac><mi>a</mi><mn>2</mn></mfrac></math> and <math><msqrt><mi>π</mi></msqrt></math>\
     and again <math><mfrac><mi>a</mi><mn>2</mn></mfrac></math></p><p hidden><math><mi>hidden</mi></math></p>";

fn render(name: &str, args: &[&str]) -> (String, String) {
    render_document(name, DOCUMENT, args)
}

fn render_document(name: &str, document: &str, args: &[&str]) -> (String, String) {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    let output = dir.join(format!("{name}.pdf"));
    std::fs::write(&input, document).unwrap();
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

/// Targets of every kind: blocks and inline elements with and without a structure element of their
/// own, empty ones, one on the second page of a paragraph, and one that is not in the structure.
const LINKS: &str = "<!doctype html><html lang=en><title>T</title>\
     <style>@page { size: 300px 200px; margin: 20px } p { margin: 0; line-height: 20px; orphans: 1; widows: 1 }</style>\
     <p><a href='#heading'>a</a> <a href='#span'>b</a> <a href='#em'>c</a> <a href='#between'>d</a> <a href='#late'>e</a> \
     <a href='#hidden'>f</a> <a href='#'>g</a> <a href='#empty'>h</a> <a href='#cell'>i</a> note<span style='float: footnote'>body</span></p>\
     <h1 id=heading>Heading</h1><p>text <span id=span lang=de>eins</span> <em id=em>zwei</em></p>\
     <a id=between></a><h2>After</h2>\
     <div><div id=empty></div><blockquote>quote</blockquote></div><section>last<div id=end></div></section>\
     <table><tr><th>x<th id=cell><tr><td>1<td>2</table>\
     <p style='break-before: page'>1<br>2<br>3<br>4<br>5<br>6<br>7<br>8<br>9<br><em id=late>late</em></p>\
     <p aria-hidden=true><b id=hidden>hidden</b></p>";

/// The array after `key`: the object that it refers to and the rest.
fn array<'a>(object: &'a str, key: &str) -> Option<(u32, &'a str)> {
    let (target, rest) = object.split_once(&format!("{key} [ "))?.1.split_once(']')?.0.split_once(" 0 R ")?;
    Some((target.parse().unwrap(), rest.trim()))
}

fn role(object: &str) -> &str {
    object.split_once("/S /").unwrap().1.split_whitespace().next().unwrap()
}

#[test]
fn destinations_lead_to_structure_elements() {
    let (_, pdf) = render_document("destinations", LINKS, &["--pdf-version", "2.0"]);
    let objects = objects(&pdf);
    let names = objects.values().find(|object| object.contains("/Dests")).unwrap();
    let named = |id: &str| {
        let entry = names.split_once(&format!("({id}) << ")).unwrap_or_else(|| panic!("no {id} in {names}")).1.split_once(">>").unwrap().0;
        let (page, point) = array(entry, "/D").unwrap();
        let (element, element_point) = array(entry, "/SD").unwrap();
        assert!(objects[&page].contains("/Type /Page"));
        (role(objects[&element]), point == element_point, element_point)
    };
    assert_eq!(named("heading").0, "H1");
    // a change of language is a `Span`; without a structure element it is the paragraph
    assert_eq!(named("span").0, "Span");
    assert_eq!(named("em").0, "P");
    // an empty element leads to what follows it
    assert_eq!(named("between").0, "H2");
    assert_eq!(named("empty").0, "BlockQuote");
    // but not to what follows the section that it is in
    assert_eq!(named("end").0, "Sect");
    for id in ["heading", "span", "em", "between", "empty", "end"] {
        assert!(named(id).1, "the position of {id}");
    }
    // the paragraph begins on the page before, where the position means nothing
    assert_eq!(named("late"), ("P", false, "/XYZ null null null"));
    // what is not in the structure and what has no content leads to something that is written
    named("hidden");
    named("cell");

    // links, footnote calls and bookmarks as well
    let actions: Vec<&str> = objects.values().copied().filter(|object| object.contains("/S /GoTo") && !object.contains("/Type /ObjStm")).collect();
    let items = actions.iter().filter(|object| object.contains("/Title")).count();
    assert_eq!((actions.len() - items, items), (10, 2));
    for action in &actions {
        let (element, _) = array(action, "/SD").unwrap_or_else(|| panic!("{action}"));
        assert!(objects[&element].contains("/Type /StructElem"), "{action}");
        assert!(!action.contains("/Dest"));
    }
    let roles: Vec<&str> = actions.iter().map(|action| role(objects[&array(action, "/SD").unwrap().0])).collect();
    assert!(roles.contains(&"Document"), "`#` is the document: {roles:?}");
}

#[test]
fn only_tagged_pdf_2_has_structure_destinations() {
    for (name, args) in [
        ("destinations_17", &[][..]),
        ("destinations_untagged", &["--pdf-version", "2.0", "--no-tags"]),
        ("destinations_pdfa", &["--pdfa", "2a"]),
    ] {
        let (_, pdf) = render_document(name, LINKS, args);
        assert!(!pdf.contains("/SD") && pdf.contains("/S /GoTo") && pdf.contains("/Dest ["), "{name}");
    }
}

#[test]
fn every_destination_of_a_cropped_document_leads_to_an_element() {
    let (_, pdf) = render_document("destinations_crop", LINKS, &["--pdf-version", "2.0", "--crop"]);
    let count = |key: &str| pdf.matches(key).count();
    assert!(count("/SD [") > 0);
    assert_eq!(count("/D ["), count("/SD ["));
}
