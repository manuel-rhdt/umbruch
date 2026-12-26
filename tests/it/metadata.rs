use crate::common;

use assert_cmd::prelude::*;

fn render_with(name: &str, html: &str, source_date_epoch: Option<&str>) -> String {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("metadata_{name}.html"));
    let output = dir.join(format!("metadata_{name}.pdf"));
    std::fs::write(&input, html).unwrap();
    let mut command = common::umbruch().unwrap();
    command.env_remove("SOURCE_DATE_EPOCH");
    if let Some(epoch) = source_date_epoch {
        command.env("SOURCE_DATE_EPOCH", epoch);
    }
    command.arg("--no-compression").arg(&input).arg(&output).assert().success();
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned()
}

fn render(name: &str, html: &str) -> String {
    render_with(name, html, None)
}

const DOCUMENT: &str = "<!doctype html><html lang=en><head><title>T</title>\
    <meta name=Author content=\"Ada  Lovelace\"><meta name=author content=\"Charles Babbage\">\
    <meta name=description content=\"A &amp; B\"><meta name=keywords content=\"engines, notes\">\
    <meta name=generator content=\"Hand\"><meta name=date content=\"2024-03-05T14:30:07Z\">\
    </head><body><p>text</p></body></html>";

#[test]
fn meta_elements_go_to_the_information_dictionary() {
    let pdf = render("info", DOCUMENT);
    assert!(pdf.contains("/Author (Ada Lovelace, Charles Babbage)"), "{pdf}");
    assert!(pdf.contains("/Subject (A & B)"));
    assert!(pdf.contains("/Keywords (engines, notes)"));
    assert!(pdf.contains("/Creator (Hand)"));
    assert!(pdf.contains("/Producer (Umbruch "));
    // the date is about the work and not about the file
    assert!(!pdf.contains("Date (D:20240305"));
}

#[test]
fn meta_elements_go_to_the_xmp_packet() {
    let pdf = render("xmp", DOCUMENT);
    assert!(pdf.contains("<dc:creator><rdf:Seq><rdf:li>Ada Lovelace</rdf:li><rdf:li>Charles Babbage</rdf:li></rdf:Seq></dc:creator>"));
    assert!(pdf.contains("A &amp; B</rdf:li></rdf:Alt></dc:description>"));
    assert!(pdf.contains("<pdf:Keywords>engines, notes</pdf:Keywords>"));
    assert!(pdf.contains("<xmp:CreatorTool>Hand</xmp:CreatorTool>"));
    assert!(pdf.contains("<dc:subject><rdf:Bag><rdf:li>engines</rdf:li><rdf:li>notes</rdf:li></rdf:Bag></dc:subject>"));
    assert!(pdf.contains("<dc:date><rdf:Seq><rdf:li>2024-03-05T14:30:07Z</rdf:li></rdf:Seq></dc:date>"));
    assert!(!pdf.contains("<xmp:CreateDate>2024") && !pdf.contains("<xmp:ModifyDate>2024"));
}

/// The dates of a PDF, from the information dictionary and the associated files.
fn dates(pdf: &str) -> Vec<&str> {
    pdf.split("Date (D:").skip(1).map(|rest| rest.split(')').next().unwrap()).collect()
}

#[test]
fn the_file_has_the_date_of_the_clock_or_of_the_environment() {
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs().to_string();
    let html = "<title>T</title><p>text</p>";
    let before = now();
    let pdf = render("clock", html);
    let after = now();
    // (the dates sort like texts)
    let date = |epoch: &str| dates(&render_with("clock_bound", html, Some(epoch)))[0].to_owned();
    let found = dates(&pdf);
    assert!(found.len() == 2 && found[0] == found[1] && found[0].ends_with('Z'), "{found:?}");
    assert!(date(&before).as_str() <= found[0] && found[0] <= date(&after).as_str(), "{found:?}");
    assert!(pdf.contains("<xmp:CreateDate>") && pdf.contains("<xmp:ModifyDate>") && !pdf.contains("dc:date"));

    let pdf = render_with("epoch", "<meta name=date content=2020-01-02><p>text</p>", Some("1709649007"));
    assert!(pdf.contains("/CreationDate (D:20240305143007Z)") && pdf.contains("/ModDate (D:20240305143007Z)"));
    assert!(pdf.contains("<xmp:CreateDate>2024-03-05T14:30:07Z</xmp:CreateDate>"));
    assert!(pdf.contains("<xmp:ModifyDate>2024-03-05T14:30:07Z</xmp:ModifyDate>"));
    assert!(pdf.contains("<rdf:li>2020-01-02</rdf:li></rdf:Seq></dc:date>"));
}

/// The head that Pandoc 3.1 writes for a title, two authors, a date, keywords and a description.
const PANDOC: &str = r#"<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" lang="en-GB" xml:lang="en-GB">
<head>
  <meta charset="utf-8" />
  <meta name="generator" content="pandoc" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0, user-scalable=yes" />
  <meta name="author" content="Jane Example" />
  <meta name="author" content="Example, Alex" />
  <meta name="dcterms.date" content="2026-12-22" />
  <meta name="keywords" content="entropy, free energy" />
  <meta name="description" content="About examples" />
  <title>On examples</title>
</head>
<body><header id="title-block-header"><h1 class="title">On examples</h1></header><p>Text.</p></body>
</html>"#;

#[test]
fn the_metadata_of_pandoc_is_kept() {
    let pdf = render("pandoc", PANDOC);
    for xml in [
        "<rdf:li xml:lang=\"x-default\">On examples</rdf:li>",
        "<dc:creator><rdf:Seq><rdf:li>Jane Example</rdf:li><rdf:li>Example, Alex</rdf:li></rdf:Seq></dc:creator>",
        "<dc:date><rdf:Seq><rdf:li>2026-12-22</rdf:li></rdf:Seq></dc:date>",
        "<dc:subject><rdf:Bag><rdf:li>entropy</rdf:li><rdf:li>free energy</rdf:li></rdf:Bag></dc:subject>",
        "<dc:language><rdf:Bag><rdf:li>en-GB</rdf:li></rdf:Bag></dc:language>",
        "<xmp:CreatorTool>pandoc</xmp:CreatorTool>",
    ] {
        assert!(pdf.contains(xml), "{xml}\n{pdf}");
    }
}

#[test]
fn dublin_core_goes_to_the_xmp_packet() {
    let pdf = render(
        "dublin_core",
        "<html lang=en><title>Heat</title><meta name=DC.title lang=de content=Wärme><meta name=dcterms.title lang=de content=Hitze>\
         <meta name=author content=A><meta name=dc.creator content=B><meta name=keywords content='a, b,'><meta name=dc.subject content='b'>\
         <meta name=dc.subject content='c, d'><meta name=dc.language content=de><meta name=dc.language content='not a tag'>\
         <meta name=date content=yesterday><meta name=dcterms.issued content=2020-06><meta name=dcterms.created content=1999>\
         <meta name=dc.identifier content=urn:x><meta name=dc.identifier content=urn:y><meta name=dc.publisher content=P>\
         <meta name=dc.contributor content=C><meta name=dc.rights content='CC BY 4.0'><meta name=dc.source content=S>\
         <meta name=dc.relation content=R><meta name=dc.type content=Text><meta name=application-name content=App>\
         <body><meta name=dc.publisher content=Body><svg><title>SVG</title></svg><p>text</p>",
    );
    for xml in [
        "<rdf:li xml:lang=\"x-default\">Heat</rdf:li><rdf:li xml:lang=\"de\">Wärme</rdf:li></rdf:Alt></dc:title>",
        // `author` comes before `dc.creator`
        "<dc:creator><rdf:Seq><rdf:li>A</rdf:li></rdf:Seq></dc:creator>",
        "<rdf:li>a</rdf:li><rdf:li>b</rdf:li><rdf:li>c, d</rdf:li></rdf:Bag></dc:subject>",
        "<rdf:li>en</rdf:li><rdf:li>de</rdf:li></rdf:Bag></dc:language>",
        // a date that cannot be read is no date, and `created` is not the date of the work
        "<dc:date><rdf:Seq><rdf:li>2020-06</rdf:li></rdf:Seq></dc:date>",
        "<dc:identifier>urn:x</dc:identifier>",
        "<rdf:li>urn:y</rdf:li>",
        "<rdf:li>P</rdf:li></rdf:Bag></dc:publisher>",
        "<rdf:li>C</rdf:li></rdf:Bag></dc:contributor>",
        "CC BY 4.0</rdf:li></rdf:Alt></dc:rights>",
        "<dc:source>S</dc:source>",
        "<rdf:li>R</rdf:li></rdf:Bag></dc:relation>",
        "<rdf:li>Text</rdf:li></rdf:Bag></dc:type>",
    ] {
        assert!(pdf.contains(xml), "{xml}\n{pdf}");
    }
    assert!(!pdf.contains("CreatorTool") && !pdf.contains("prism"));
}

const ARTICLE: &str = "<!doctype html><html lang=en><title>On examples</title><meta name=citation_author content='Example, Jane'>\
    <meta name=citation_publication_date content=2020/6/15><meta name=citation_doi content=https://doi.org/10.1234/x>\
    <meta name=citation_journal_title content='Journal of Examples'><meta name=citation_issn content=0031-899X>\
    <meta name=citation_volume content=7><meta name=citation_issue content=2>\
    <meta name=citation_firstpage content=12><meta name=citation_lastpage content=19>\
    <meta name=dc.title lang=de content=Beispiele><meta name=dc.identifier content=urn:x><meta name=dc.identifier content=urn:y>\
    <meta name=dc.rights content='CC BY 4.0'><meta name=dc.publisher content=P><body><h1>On examples</h1><p>text</p>";

#[test]
fn the_citation_of_an_article_goes_to_prism() {
    let pdf = render("article", ARTICLE);
    for xml in [
        "<rdf:li>Example, Jane</rdf:li></rdf:Seq></dc:creator>",
        "<rdf:li>2020-06-15</rdf:li></rdf:Seq></dc:date>",
        "xmlns:prism=\"http://prismstandard.org/namespaces/basic/3.0/\"",
        "<prism:doi>10.1234/x</prism:doi>",
        "<prism:aggregationType>journal</prism:aggregationType>",
        "<prism:publicationName>Journal of Examples</prism:publicationName>",
        "<prism:issn>0031-899X</prism:issn>",
        "<prism:volume>7</prism:volume>",
        "<prism:number>2</prism:number>",
        "<prism:startingPage>12</prism:startingPage>",
        "<prism:endingPage>19</prism:endingPage>",
        "<dc:identifier>urn:x</dc:identifier>",
    ] {
        assert!(pdf.contains(xml), "{xml}\n{pdf}");
    }
    // the DOI is the identifier if there is no other
    let pdf = render("doi", "<meta name=citation_doi content=10.1234/x><p>text</p>");
    assert!(pdf.contains("<dc:identifier>doi:10.1234/x</dc:identifier>"));
}

#[test]
fn files_with_all_metadata_conform() {
    let Some(lib) = crate::conformance::verapdf_lib() else {
        eprintln!("skipped: VERAPDF_LIB is not set (see tools/fetch_verapdf.sh)");
        return;
    };
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join("metadata_conformance.html");
    std::fs::write(&input, ARTICLE).unwrap();
    // PDF/A-1 wants the dates of the dictionary and of XMP to be the same
    std::thread::scope(|scope| {
        for level in ["1b", "2a", "3b", "ua1"] {
            let (dir, input, lib) = (&dir, &input, &lib);
            scope.spawn(move || {
                let output = dir.join(format!("metadata_conformance_{level}.pdf"));
                let mut command = common::umbruch().unwrap();
                if level != "ua1" {
                    command.args(["--pdfa", level]);
                }
                command.arg(input).arg(&output).assert().success();
                assert!(crate::conformance::validate(lib, level, &[output]).is_empty(), "{level}");
            });
        }
    });
}

#[test]
fn the_same_document_with_the_same_date_is_the_same_file() {
    let [first, second, later] = ["1709649007", "1709649007", "1709649008"].map(|epoch| render_with(&format!("same_{epoch}"), DOCUMENT, Some(epoch)));
    assert_eq!(first, second);
    assert_ne!(first, later);
}

#[test]
fn a_date_of_the_environment_that_is_none_is_not_that_of_the_clock() {
    let dir = crate::common::tmp_dir(module_path!());
    let (input, output) = (dir.join("metadata_no_date.html"), dir.join("metadata_no_date.pdf"));
    std::fs::write(&input, DOCUMENT).unwrap();
    for epoch in ["yesterday", "", "-1", "999999999999999"] {
        let result = common::umbruch().unwrap().env("SOURCE_DATE_EPOCH", epoch).arg("--no-compression").arg(&input).arg(&output).output().unwrap();
        assert!(result.status.success() && String::from_utf8_lossy(&result.stderr).contains("SOURCE_DATE_EPOCH"), "{epoch}");
        let pdf = String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(&output).unwrap())).into_owned();
        assert!(dates(&pdf).is_empty() && !pdf.contains("<xmp:CreateDate>"), "{epoch}");
    }
}
