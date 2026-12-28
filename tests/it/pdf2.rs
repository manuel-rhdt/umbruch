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
    common::umbruch().unwrap().args(args).arg("--no-compression").arg(&input).arg(&output).assert().success();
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
     <p style='break-before: page'>1<br>2<br>3<br>4<br>5<br>6<br>7<br>8<br>9<br><i id=late>late</i></p>\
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
    // a change of language is a `Span`; emphasis has an element too
    assert_eq!(named("span").0, "Span");
    assert_eq!(named("em").0, "Em");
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

/// HTML that nests its elements in ways that PDF 2.0 does not allow (or needs more for), with
/// everything that a claim of PDF/UA-2 needs.
pub(crate) const NESTED: &str = "<!doctype html><html lang=en><title>T</title>\
     <nav role=doc-toc><h2>Contents</h2><ol><li><a href='#one'>One</a><ol><li><a href='#two'>Two</a></li></ol></li></ol></nav>\
     <main><article><h1 id=one>One <div>block</div></h1>\
     <p>text<span style='float: footnote'>body <b>bold</b></span> <code>a <code>b</code></code> <q>quote</q></p></article>\
     <article><h2 id=two>Two</h2><ul><li>a<ul><li>b</ul><ul><li>c</ul></ul>\
     <table><caption>C</caption><tr><th>x<th>y<th>z<tr><td colspan=9><blockquote>quoted</blockquote>\
     <tr><td rowspan=5>1</table>\
     <figure><p>before</p><figcaption>middle</figcaption><p>after</p></figure></article></main>\
     <ul style='list-style: \"- \"'><li>dash</ul><div role=note>note</div><div role=heading aria-level=9>deep</div>\
     <p><a href='https://example.org/'><svg width=9 height=9><title>drawing</title><rect width=9 height=9 /></svg></a>\
     <svg width=9 height=9 role=none><rect width=9 height=9 /></svg></p>\
     <section style='display: contents'><p>in contents</p></section><div role=math>x + y</div>\
     <div role=table><div><div role=caption>not a table</div></div></div>";

/// The structure as nested roles, from the `Document` down: `P(Link Span(Code))`.
fn structure(objects: &std::collections::BTreeMap<u32, &str>) -> String {
    fn write(objects: &std::collections::BTreeMap<u32, &str>, number: u32, out: &mut String) {
        let object = objects[&number];
        out.push_str(role(object));
        let Some(kids) = object.split_once("/K [") else { return };
        // (dictionaries among the kids are annotations and content on other pages)
        let mut kids = kids.1.split_once(']').unwrap().0.to_owned();
        while let Some(start) = kids.find("<<") {
            let end = start + kids[start..].find(">>").unwrap() + 2;
            kids.replace_range(start..end, "");
        }
        // (numbers that no ` 0 R` follows are content on the page)
        let mut parts: Vec<&str> = kids.split(" 0 R").collect();
        parts.pop();
        let elements: Vec<u32> = parts.iter().map(|part| part.split_whitespace().last().unwrap().parse().unwrap()).collect();
        if elements.is_empty() {
            return;
        }
        out.push('(');
        for (index, kid) in elements.into_iter().enumerate() {
            out.push_str(if index > 0 { " " } else { "" });
            write(objects, kid, out);
        }
        out.push(')');
    }
    let document = objects.iter().find(|(_, object)| object.contains("/S /Document") && !object.contains("/Type /ObjStm")).unwrap();
    let mut out = String::new();
    write(objects, *document.0, &mut out);
    out
}

#[test]
fn the_structure_follows_the_containment_rules_of_pdf_2() {
    let (header, pdf) = render_document("nested", NESTED, &["--pdfua", "2"]);
    assert_eq!(header, "%PDF-2.0");
    assert!(pdf.contains("<pdfuaid:part>2</pdfuaid:part>") || pdf.contains("pdfuaid:part=\"2\""));
    let objects = objects(&pdf);
    let tree = structure(&objects);
    for part in [
        // the heading of the contents is next to them
        "Sect(H2 TOC(TOCI(Lbl Reference(Link)) TOC(TOCI(Lbl Reference(Link)))))",
        // an article in an article, a block in a heading, a footnote
        "Sect(Art(H1(NonStruct(Span)) P(Reference(Link) FENote(P) Code(Span) Quote))",
        // a list in a list is in an item, a quotation is not in a cell, short rows are filled up
        "LI(Lbl LBody(L(LI(LBody)) L(LI(LBody))))",
        "TR(TH TH TH) TR(TD(Div(P))) TR(TD TD TD)",
        "Sect(P P P)",
        "Aside H7 P(Link(Figure))",
        "Sect(P) Formula",
        // a table without rows
        "Formula Div(Sect(Caption))",
    ] {
        assert!(tree.contains(part), "no {part} in {tree}");
    }
    let of = |name: &str| -> Vec<&str> {
        objects.values().copied().filter(|object| object.contains("/Type /StructElem") && !object.contains("/Type /ObjStm") && role(object) == name).collect()
    };
    // the elements that only PDF 2.0 has are in its namespace
    for name in ["Document", "Aside", "FENote", "H7"] {
        assert!(!of(name).is_empty() && of(name).iter().all(|object| object.contains("/NS ")), "{name}");
    }
    assert!(of("P").iter().all(|object| !object.contains("/NS ")));
    // entries of the contents refer to the headings, the footnote and its call to each other
    let refers_to = |object: &str| role(objects[&reference(object, "/Ref [")]).to_owned();
    assert_eq!(of("TOCI").iter().map(|entry| refers_to(entry)).collect::<Vec<_>>(), ["H1", "H2"]);
    let note = of("FENote")[0];
    assert!(note.contains("/NoteType /Footnote"));
    let call = objects[&reference(note, "/Ref [")];
    assert_eq!((role(call), refers_to(call).as_str()), ("Reference", "FENote"));
    // an image is the content of its figure, and one that is a decoration is not there
    assert!(of("Figure").len() == 1 && of("Figure")[0].contains("/Alt (drawing)"));
    // the marker is a label, so the numbering is not `None`; the spans end with the table
    assert!(!pdf.contains("/ListNumbering /None") && pdf.contains("/ListNumbering /Unordered"));
    assert!(pdf.contains("/ColSpan 3") && !pdf.contains("/ColSpan 9") && !pdf.contains("/RowSpan 5"));
}

#[test]
fn pdf_1_7_keeps_its_structure() {
    let (_, pdf) = render_document("nested_17", NESTED, &[]);
    assert!(pdf.contains("/S /Note") && pdf.contains("/ColSpan 9"));
    for name in ["/S /FENote", "/S /Aside", "/S /H7", "/S /Em", "/NS ", "/Namespaces", "/Ref "] {
        assert!(!pdf.contains(name), "{name}");
    }
    // what is in an element without a box, or has the role of a formula, is in the structure
    let tree = structure(&objects(&pdf));
    assert!(tree.contains("Sect(P) Formula"), "{tree}");
    // so is an image, unless it is a decoration
    assert!(tree.contains("P(Link(Figure))") && pdf.contains("/Alt (drawing)"), "{tree}");
}

#[test]
fn the_claim_of_pdfua_2_names_what_the_document_lacks() {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join("claim.html");
    let output = dir.join("claim.pdf");
    let error = |document: &str, args: &[&str]| {
        std::fs::write(&input, document).unwrap();
        let _ = std::fs::remove_file(&output);
        let result = common::umbruch().unwrap().args(args).arg(&input).arg(&output).output().unwrap();
        assert!(!result.status.success() && !output.exists(), "{document} {args:?}");
        String::from_utf8_lossy(&result.stderr).into_owned()
    };
    let svg = "<svg width=9 height=9><rect width=9 height=9 /></svg>";
    for (body, message) in [
        (svg.to_owned(), "text alternative"),
        ("<nav role=doc-toc><ul><li>Plain</ul></nav>".to_owned(), "table of contents"),
        ("<p aria-hidden=true><a href='#'>x</a></p>".to_owned(), "aria-hidden"),
        ("<p>\u{e000}</p>".to_owned(), "private use"),
    ] {
        let document = format!("<!doctype html><html lang=en><title>T</title>{body}");
        let message_found = error(&document, &["--pdfua", "2"]);
        assert!(message_found.contains("PDF/UA-2") && message_found.contains(message), "{message_found}");
    }
    let message = error("<p>x</p>", &["--pdfua", "2"]);
    assert!(message.contains("`lang`") && message.contains("<title>"), "{message}");
    for args in [
        &["--pdfua", "1"][..],
        &["--pdfua", "2", "--pdf-version", "1.7"],
        &["--pdfua", "2", "--pdfa", "2b"],
        &["--pdfua", "2", "--no-tags"],
    ] {
        error(NESTED, args);
    }
}

#[test]
fn an_empty_cell_in_an_element_that_is_not_part_of_the_table_is_written() {
    for args in [&[][..], &["--pdf-version", "2.0"]] {
        render_document("empty_cell", "<table><tr><th>x</th></tr><tfoot role=heading><tr><td></td></tr></tfoot></table>", args);
    }
}

/// Elements with `opacity`: with text, an image and shapes, one in another, one that is a part of a
/// paragraph, one on two pages, and one without content. And drawings with everything that is an
/// artifact outside of them.
pub(crate) const GROUPS: &str = "<!doctype html><html lang=en><title>T</title>\
     <style>@page { size: 300px 200px; margin: 20px } p { margin: 0; line-height: 20px }</style>\
     <p>before <span style='opacity: .5; display: inline-block'>inside</span> after</p>\
     <div style='opacity: .5; border: 1px solid; background: linear-gradient(red, blue)'><h1>Title</h1>\
     <p style='opacity: .5'>nested <a href='https://example.org/'>link</a></p>\
     <svg width=20 height=20 role=img aria-label=drawing><defs><linearGradient id=g><stop stop-color=red /><stop offset=1 stop-color=blue /></linearGradient></defs>\
     <rect width=9 height=9 fill='url(#g)' /><g opacity='.5'><rect width=5 height=5 /><circle r=5 /></g><text y=9>t</text></svg></div>\
     <div style='opacity: .5; background: red; height: 5px'></div>\
     <div style='opacity: .5; break-before: page'><p>1<br>2<br>3<br>4<br>5<br>6<br>7<br>8<br>9<br>10</p></div>";

#[test]
fn the_content_of_transparency_groups_is_in_the_structure() {
    for (name, args) in [("groups_17", &[][..]), ("groups_20", &["--pdfua", "2"])] {
        let (_, pdf) = render_document(name, GROUPS, args);
        let objects = objects(&pdf);
        let tree = structure(&objects);
        assert!(tree.contains("H1 P(Link) P(Figure)"), "{tree}");
        // the forms with content of the structure have keys in the parent tree of their own
        let forms: Vec<(&u32, &&str)> = objects.iter().filter(|(_, object)| object.contains("/Subtype /Form") && object.contains("/StructParents")).collect();
        let mut keys: Vec<&str> = objects
            .values()
            .filter(|object| !object.contains("/Type /ObjStm"))
            .filter_map(|object| object.split_once("/StructParents ")?.1.split_whitespace().next())
            .collect();
        let count = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), count, "{name}");
        assert!(forms.len() >= 3, "{name}: {}", forms.len());
        for (number, form) in forms {
            assert!(form.contains("/MCID 0"), "{name}: {form}");
            assert!(pdf.contains(&format!("/Stm {number} 0 R")), "{name}: no element refers to {number}");
        }
    }
}

/// Notes, two of them with the same `id`.
pub(crate) const NOTES: &str = "<!doctype html><html lang=en><title>T</title><h1>Notes</h1>\
     <div role=note id=a>one</div><p>text <span role=note id=a>two</span></p><aside role=note><p>three</p></aside>\
     <p>call<span style='float: footnote'>four</span> and<span style='float: footnote'>five</span></p>";

#[test]
fn the_notes_of_pdf_1_7_have_unique_identifiers() {
    let (_, pdf) = render_document("notes_17", NOTES, &[]);
    let objects = objects(&pdf);
    let notes: Vec<&str> = objects
        .values()
        .copied()
        .filter(|object| object.contains("/Type /StructElem") && !object.contains("/Type /ObjStm") && role(object) == "Note")
        .collect();
    assert_eq!(notes.len(), 5);
    // the body of a footnote follows its call
    let tree = structure(&objects);
    assert!(tree.ends_with("P(Reference(Link) Note(P) Reference(Link) Note(P)))"), "{tree}");
    let root = objects.values().find(|object| object.contains("/IDTree") && !object.contains("/Type /ObjStm")).unwrap();
    for number in 1..=5 {
        let id = format!("(note-{number})");
        let with_id: Vec<&&str> = notes.iter().filter(|note| note.contains(&format!("/ID {id}"))).collect();
        assert_eq!(with_id.len(), 1, "{id}");
        // the tree of the identifiers leads to the element
        assert_eq!(objects[&reference(root, &id)], *with_id[0]);
    }
    // PDF 2.0 has no `Note`
    let (_, pdf) = render_document("notes_20", NOTES, &["--pdf-version", "2.0"]);
    assert!(!pdf.contains("/IDTree") && !pdf.contains("/S /Note"));
}

/// The text of the paragraphs of a document, line ends included, as the glyphs say it.
fn painted_text(name: &str, html: &str) -> Vec<String> {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = crate::common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--dump-layout", "-"])
        .arg(&input)
        .arg(dir.join(format!("{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let dump: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let paragraphs = dump["paint"]["text"].as_array().unwrap();
    paragraphs
        .iter()
        .map(|paragraph| paragraph["pieces"].as_array().unwrap().iter().map(|piece| piece["text"].as_str().unwrap()).collect())
        .collect()
}

/// The words on both sides of a line break are not one word.
#[test]
fn the_white_space_at_line_breaks_is_text() {
    let page = "<!doctype html><html lang=en><title>T</title><style>@page { size: 300px 300px; margin: 20px } p, pre { width: 60px }</style>";
    for (name, html, text) in [
        ("wrap", "<p>first <b>second</b> third</p>", "first second third"),
        ("wrap_link", "<p><a href='https://e.org/'>first</a> second</p>", "first second"),
        ("wrap_nowrap", "<p><span style='white-space: nowrap'>first </span>second</p>", "first second"),
        ("wrap_wbr", "<p>first<wbr>second</p>", "firstsecond"),
        ("wrap_break_spaces", "<p style='white-space: break-spaces'>first   second</p>", "first   second"),
        ("wrap_pre_line", "<p style='white-space: pre-line'>first  second \n third</p>", "first second\nthird"),
        ("wrap_pre_new_line", "<p style='white-space: pre-wrap'>first  \nsecond</p>", "first  \nsecond"),
        ("plaintext", "<p style='unicode-bidi: plaintext'>\u{5d0}\u{5d1}\u{5d2} \u{5d3}\u{5d4}\u{5d5}<br>one</p>", "\u{5d0}\u{5d1}\u{5d2} \u{5d3}\u{5d4}\u{5d5}\none"),
        ("wrap_pre", "<p style='white-space: pre-wrap'>first   second</p>", "first   second"),
        // (a break that is not at white space has none)
        ("wrap_dash", "<p>first-second</p>", "first-second"),
        ("wrap_cjk", "<p style='width: 20px'>a\u{200b}b</p>", "a\u{200b}b"),
        ("br", "<p>one<br>two <br><br>three<br></p>", "one\ntwo\n\nthree"),
        ("pre", "<pre>{\n  a\n\n}\n</pre>", "{\n  a\n\n}"),
        ("rtl", "<p dir=rtl>first second</p>", "first second"),
    ] {
        assert_eq!(painted_text(name, &format!("{page}{html}")), [text], "{name}");
    }
}

#[test]
fn a_new_line_does_not_change_the_text_of_the_glyph_before_it() {
    let (_, pdf) = render_document("new_lines", "<!doctype html><html lang=en><title>T</title><pre>{\n{ }\n\n}</pre>", &["--pdf-version", "2.0"]);
    let objects = objects(&pdf);
    // three line ends stand for new lines, and nothing else needs its text given; the lines are
    // one sequence of marked content
    assert_eq!(pdf.matches("/ActualText").count(), 3);
    assert!(pdf.contains("/MCID 0") && !pdf.contains("/MCID 1"));
    let maps = objects.values().filter(|object| object.contains("beginbfchar") || object.contains("beginbfrange"));
    for map in maps {
        assert!(map.contains("<007B>") && !map.contains("<007B000A>"), "{map}");
    }
}

/// Emphasis, sub- and superscripts: in each other, in a heading, a link and code, around a footnote,
/// with a language, by their roles, and where they are no stretch of text.
pub(crate) const TEXT_LEVEL: &str = "<!doctype html><html lang=en><title>T</title><h1>An <em>important</em> title</h1>\
     <p>H<sub>2</sub>O and <strong>x<sup>2</sup> <em>both</em></strong> <a href='https://example.org/'><em>link</em></a>\
     <code>a <strong>b</strong></code></p>\
     <p><em>note<span style='float: footnote'>body</span></em> <em lang=de>eins</em></p>\
     <p><span role=strong>role</span> <span role=superscript>up</span> <i>i</i> <b>b</b></p>\
     <em>between blocks</em><strong><div>block</div></strong><em style='display: block'>block</em><ul role=strong><li>item</ul>\
     <nav role=doc-toc><ul><li><em><a href='#'>entry</a></em></ul></nav>";

#[test]
fn emphasis_and_positions_of_text_are_in_the_structure_of_pdf_2() {
    let (_, pdf) = render_document("text_level_20", TEXT_LEVEL, &["--pdfua", "2"]);
    let objects = objects(&pdf);
    let tree = structure(&objects);
    for part in [
        "H1(Em) P(Span Strong(Span Em) Link(Em) Code(Strong)) P(Em(Reference(Link) FENote(P)) Em) P(Strong Span)",
        // (a block is not a stretch of text)
        "P(Em) Div(P) Div(P) L(LI(Lbl LBody)) TOC(TOCI(Lbl",
        "Reference(Link)",
    ] {
        assert!(tree.contains(part), "no {part} in {tree}");
    }
    let elements = || objects.values().filter(|object| object.contains("/Type /StructElem") && !object.contains("/Type /ObjStm"));
    let position = |position: &str| elements().filter(|object| object.contains(position)).map(|object| role(object)).collect::<Vec<_>>();
    assert_eq!(position("/TextPosition /Sub"), ["Span"]);
    assert_eq!(position("/TextPosition /Sup"), ["Span", "Span"]);
    assert!(elements().filter(|object| matches!(role(object), "Em" | "Strong")).all(|object| object.contains("/NS ")));
}

/// PDF 1.7 has no elements for them: the text is in the element around them, in its place.
#[test]
fn emphasis_is_a_part_of_the_text_in_pdf_1_7() {
    let (_, pdf) = render_document("text_level_17", TEXT_LEVEL, &[]);
    assert!(!pdf.contains("/TextPosition") && !pdf.contains("/Em") && !pdf.contains("/Strong"));
    let objects = objects(&pdf);
    let tree = structure(&objects);
    // (the change of the language needs an element)
    assert!(tree.starts_with("Document(H1 P(Link Code) P(Reference(Link) Note(P) Span) P P Div(P) Div(P) L("), "{tree}");
    let heading = objects.values().find(|object| object.contains("/Type /StructElem") && role(object) == "H1").unwrap();
    // (footnotes are painted first)
    assert!(heading.contains("/K [ 2 3 4 ]"), "{heading}");
}

/// The space at a line break is drawn with the font of the text before it, so it does not bring a font
/// into the file that no text is drawn with.
#[test]
fn the_space_at_a_line_break_needs_no_font_of_its_own() {
    let fonts = |name: &str, text: &str| {
        let html = format!("<!doctype html><html lang=en><title>T</title><p style='font-family: \"TeX Gyre Heros\"'>{text}</p>");
        let (_, pdf) = render_document(name, &html, &[]);
        objects(&pdf).values().filter(|object| object.contains("/Subtype /Type0") && !object.contains("/Type /ObjStm")).count()
    };
    let hebrew = "\u{5d0}\u{5d1}";
    assert_eq!(fonts("space_font_br", &format!("{hebrew}<br>{hebrew}")), fonts("space_font", hebrew));
}

/// Links to places in the document, with the DPUB-ARIA roles of citations and notes: a bibliography
/// like the one of Pandoc and one that is a list of HTML, and notes at the end and beside the text.
pub(crate) const CITATIONS: &str = "<!doctype html><html lang=en><title>T</title><h1 id=intro>Intro</h1>\
     <p>Cited [<a href='#shannon' role=doc-biblioref>1</a>, <a href='#berg' role=doc-biblioref>2</a>] and \
     <a href='#berg' role=doc-biblioref aria-label='Berg 1977'>[2]</a>, see <a href='#intro'>Section 1</a>, <a href='#eq'>(1)</a>, \
     <a href='#'>top</a>, <a href='#nowhere'>nowhere</a> and <a href='https://example.org/'>elsewhere</a>.\
     <a href='#n1' id=r1 role=doc-noteref>1</a> <a href='#n2' id=r2 role=doc-noteref>2</a> <a href='#n1' role=doc-noteref>1</a></p>\
     <p><span id=eq><math><mi>x</mi></math></span></p>\
     <aside id=n2 role=doc-footnote><p>Beside. <a href='#r2' role=doc-backlink>back</a></p></aside>\
     <section role=doc-bibliography><h2>References</h2>\
     <div role=list><div id=shannon role=listitem><div>[1]</div><div>C. E. Shannon, <q>A <em>Theory</em></q><span hidden>no</span>, \
     <a href='https://example.org/bstj'>BSTJ</a>.</div></div></div>\
     <ol><li id=berg>H. C. Berg, <q>Physics</q>.</li><li id=math>On <math><mi>x</mi></math>.</li></ol>\
     <p id=other>Not in a list.</p></section>\
     <p><a href='#math' role=doc-biblioref>3</a> <a href='#other' role=doc-biblioref>4</a></p>\
     <section role=doc-endnotes><ol><li id=n1><p>At the end. <a href='#r1' role=doc-backlink>back</a></p></li></ol></section>";

#[test]
fn links_in_the_text_are_references_to_what_they_lead_to() {
    let (_, pdf) = render_document("citations_20", CITATIONS, &["--pdfua", "2"]);
    let objects = objects(&pdf);
    let tree = structure(&objects);
    for part in [
        // links out of the document or to all of it are not references; the first four and the notes are
        "P(Reference(Link) Reference(Link) Reference(Link) Reference(Link) Reference(Link) Link Link Link \
         Reference(Link) Reference(Link) Reference(Link)) P(Formula)",
        // a note is one where it is, or in its item; the link back is not a reference
        "FENote(P(Link))",
        "L(LI(Lbl LBody(FENote(P(Link)))))",
        // (a `Quote` may not be in a `BibEntry`, and a formula is worth more than the entry)
        "L(LI(LBody(BibEntry(Div(P) Div(P(Quote(Em) Link))))))",
        "L(LI(Lbl LBody(BibEntry(Span))) LI(Lbl LBody(Div(Formula)))) P(BibEntry)",
    ] {
        assert!(tree.contains(part), "no {part} in {tree}");
    }
    let elements = |name: &str| -> Vec<(u32, &str)> {
        let elements = objects.iter().filter(|(_, object)| object.contains("/Type /StructElem") && !object.contains("/Type /ObjStm"));
        elements.filter(|(_, object)| role(object) == name).map(|(&number, &object)| (number, object)).collect()
    };
    let refers_to = |object: &str| -> Vec<u32> {
        let Some((_, numbers)) = object.split_once("/Ref [ ") else { return vec![] };
        numbers.split_once(" ]").unwrap().0.split(" 0 R").filter_map(|number| number.trim().parse().ok()).collect()
    };
    let roles: Vec<&str> = elements("Reference")
        .iter()
        .map(|(_, reference)| {
            let [target] = refers_to(reference)[..] else { panic!("{reference}") };
            role(objects[&target])
        })
        .collect();
    assert_eq!(roles, ["LI", "LI", "LI", "H1", "Formula", "FENote", "FENote", "FENote", "LI", "P"]);
    assert!(elements("Link").iter().all(|(_, link)| refers_to(link).is_empty()));
    // PDF/UA-2 wants that a note refers to everything that refers to it; an entry does not
    let mut kinds = vec![];
    for (number, note) in elements("FENote") {
        let kind = note.split_once("/NoteType /").unwrap().1.split_whitespace().next().unwrap();
        kinds.push((kind, refers_to(note).len()));
        assert!(refers_to(note).iter().all(|call| refers_to(objects[call]) == [number]), "{note}");
    }
    assert_eq!(kinds, [("Footnote", 1), ("Endnote", 2)]);
    assert!(elements("LI").iter().chain(&elements("BibEntry")).all(|(_, object)| refers_to(object).is_empty()));
}

/// PDF 1.7 has notes and entries as well, but no references between elements.
#[test]
fn citations_and_endnotes_are_in_the_structure_of_pdf_1_7() {
    let (_, pdf) = render_document("citations_17", CITATIONS, &[]);
    assert!(pdf.contains("/Contents (Berg 1977)"));
    let tree = structure(&objects(&pdf));
    for part in ["Note(P(Link))", "L(LI(Lbl LBody(Note(P(Link)))))", "LI(Lbl LBody(BibEntry(Formula)))", "Reference(Link)"] {
        assert!(tree.contains(part), "no {part} in {tree}");
    }
    assert!(!pdf.contains("/Ref ") && !pdf.contains("/FENote"));
}

/// The roles for items that DPUB-ARIA 1.1 deprecates, as Docutils writes them.
#[test]
fn entries_and_endnotes_with_a_role_are_items_of_their_list() {
    let html = "<!doctype html><html lang=en><title>T</title><div role=list><div role=doc-biblioentry>entry</div></div>\
                <div role=list><div role=doc-endnote>note</div><div role=doc-endnote aria-hidden=true>hidden</div></div>\
                <div role=doc-biblioentry>alone</div>";
    let (_, pdf) = render_document("dpub_items", html, &[]);
    assert_eq!(structure(&objects(&pdf)), "Document(L(LI(LBody(BibEntry))) L(LI(LBody(Note(P)))) Div(P(BibEntry)))");
    // an item without a list is one note and not two
    let html = "<!doctype html><html lang=en><title>T</title><p><a href='#n' role=doc-noteref>1</a></p><div role=listitem id=n>note</div>";
    let (_, pdf) = render_document("dpub_item_alone", html, &["--pdfua", "2"]);
    assert_eq!(pdf.matches("/S /FENote").count(), 1);
}
