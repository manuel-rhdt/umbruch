use crate::common;

use assert_cmd::prelude::*;

fn render(name: &str, html: &str, args: &[&str]) -> String {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("named_{name}.html"));
    let output = dir.join(format!("named_{name}.pdf"));
    std::fs::write(&input, html).unwrap();
    common::umbruch().unwrap().args(args).arg("--no-compression").arg(&input).arg(&output).assert().success();
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned()
}

fn count(pdf: &str, needle: &str) -> usize {
    pdf.matches(needle).count()
}

#[test]
fn ids_are_named_destinations() {
    let pdf = render(
        "ids",
        "<div id=intro>Intro</div><p id=\"b\">x</p><div style=\"break-before: page\" id=later>y</div>\
         <p id=hidden style=\"display:none\">z</p><p id=intro>second intro</p>",
        &[],
    );
    assert_eq!(count(&pdf, "/Dests"), 1);
    // sorted by name; the hidden element and the second `intro` are not there
    let at = |name: &str| pdf.find(&format!("({name})")).unwrap_or_else(|| panic!("no destination {name}"));
    assert!(at("b") < at("intro") && at("intro") < at("later"));
    assert_eq!(count(&pdf, "(hidden)"), 0);
    assert_eq!(count(&pdf, "(intro)"), 1);
    assert_eq!(count(&pdf, "/XYZ"), 3);
}

#[test]
fn a_document_without_ids_has_no_names() {
    let pdf = render("none", "<p>text</p>", &[]);
    assert_eq!(count(&pdf, "/Dests"), 0);
}

#[test]
fn named_destinations_work_in_cropped_documents() {
    let pdf = render("crop", "<p id=a>text</p>", &["--crop"]);
    assert_eq!(count(&pdf, "(a)"), 1);
}

#[test]
fn links_and_names_share_positions_across_layout_contexts() {
    let pdf = render(
        "layout_contexts",
        r##"<!doctype html>
<style>
@page { size: 400pt 400pt; margin: 20pt }
@page :first { size: 400pt 460pt }
body { margin: 0; font: 10pt/12pt serif }
p, td { margin: 0; padding: 0 }
section { break-before: page; position: relative; }
aside { position: absolute; top: 100pt; left: 80pt }
.columns { column-count: 2; column-gap: 0 }
.columns p { height: 20pt }
.columns p + p { break-before: column }
.note { float: footnote }
</style>
<p><a href="#row-target">row</a> <a href="#cell-target">cell</a>
<a href="#cell-inline">table text</a> <a href="#positioned">positioned box</a>
<a href="#positioned-inline">positioned text</a> <a href="#empty">empty inline</a>
<a href="#contents">boxless wrapper</a> <a href="#column">column</a>
<a href="#between-blocks">between</a> <a href="#note-inline">note</a></p>
<section>
<table><tr id="row-target"><td id="cell-target">Before <em id="cell-inline">in a cell</em></td></tr></table>
<aside id="positioned">Before <span id="positioned-inline">positioned text</span><a id="empty"></a> after</aside>
<a id="between-blocks"></a>
<p>Before <span id="contents" style="display: contents"><em>boxless wrapper</em></span></p>
<div class="columns"><p>First column</p><p>Before <span id="column">second column</span></p></div>
<p>A note<span class="note">Before <em id="note-inline">inside a footnote</em></span>.</p>
</section>"##,
        &["--no-system-fonts"],
    );
    assert!(pdf.contains("/MediaBox [ 0 0 399.98 459.98 ]"));
    let kids = pdf.split_once("/Kids [ ").expect("page tree").1;
    let mut pages = kids.split(" R");
    pages.next().unwrap();
    let second_page = format!("{} R", pages.next().unwrap().trim());

    let destination = |name| {
        let start = pdf.split_once(&format!("({name}) [ ")).expect(name).1;
        let point = start.split_once(" ]").expect("destination end").0;
        assert!(point.starts_with(&format!("{second_page} /XYZ ")), "{name}: {point}");
        assert!(pdf.contains(&format!("/D [ {point} ]")), "GoTo target for {name}");
        let mut coordinates = point.split_once("/XYZ ").unwrap().1.split_whitespace();
        let x: f32 = coordinates.next().unwrap().parse().unwrap();
        let y: f32 = coordinates.next().unwrap().parse().unwrap();
        (x, y)
    };

    let row = destination("row-target");
    let cell = destination("cell-target");
    let cell_inline = destination("cell-inline");
    assert!(cell_inline.0 > cell.0 && cell.1 <= row.1);
    let positioned = destination("positioned");
    let positioned_inline = destination("positioned-inline");
    let empty = destination("empty");
    assert!((positioned.0 - 100.0).abs() < 0.1 && (positioned.1 - 280.0).abs() < 0.1, "{positioned:?}");
    assert!(positioned_inline.0 > positioned.0 && empty.0 > positioned_inline.0);
    assert!((positioned_inline.1 - empty.1).abs() < 0.1);
    assert!(destination("contents").1 > positioned.1);
    assert!(destination("column").0 > 200.0);
    assert!((destination("between-blocks").1 - destination("contents").1).abs() < 0.1);
    assert!(destination("note-inline").1 < positioned.1);
    // The ten author links and the generated footnote call are all internal links.
    assert_eq!(count(&pdf, "/S /GoTo"), 11);
    assert_eq!(count(&pdf, "/S /URI"), 0);
}

#[test]
fn an_empty_target_behind_a_br_at_the_end_of_a_block_is_kept() {
    // (the targets are on the line that the `<br>` ends, and have none of their own)
    let pdf = render(
        "behind_br",
        "<style>@page { size: 200pt 100pt; margin: 0 } body { margin: 0; font: 10pt/20pt serif }</style>\
         <div>one<br><a id=q></a></div><div>two<br><b><a id=r></a></b><i id=s></i></div><div id=t>end</div>",
        &[],
    );
    let y = |name: &str| -> f32 {
        let (_, value) = pdf.split_once(&format!("({name}) [ ")).unwrap_or_else(|| panic!("no destination {name}"));
        let (_, place) = value.split_once("/XYZ ").unwrap();
        place.split_whitespace().nth(1).unwrap().parse::<f32>().unwrap().round()
    };
    assert_eq!([y("q"), y("r"), y("s"), y("t")], [100.0, 80.0, 80.0, 60.0]);
}

#[test]
fn an_empty_target_without_a_line_is_where_its_block_is() {
    let pdf = render(
        "without_line",
        "<style>@page { size: 200pt 200pt; margin: 0 } body, p { margin: 0; font: 10pt/20pt serif }</style>\
         <p>one</p><div><a id=q></a></div><p>two</p><p><b><i><a id=r></a></i></b></p><p>three</p>\
         <div><b><a id=s></a></b><p>four</p></div><div><p>five</p><b><i id=t></i></b></div><div><bdi id=u></bdi></div><p id=v>end</p>",
        &[],
    );
    let y = |name: &str| -> f32 {
        let (_, value) = pdf.split_once(&format!("({name}) [ ")).unwrap_or_else(|| panic!("no destination {name}"));
        let (_, place) = value.split_once("/XYZ ").unwrap();
        place.split_whitespace().nth(1).unwrap().parse::<f32>().unwrap().round()
    };
    // (`t` is behind the last block, and leads to it)
    assert_eq!(["q", "r", "s", "t", "u", "v"].map(y), [180.0, 160.0, 140.0, 120.0, 100.0, 100.0]);
}
