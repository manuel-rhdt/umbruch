use crate::common;
use serde_json::Value;

#[derive(Debug)]
struct Paragraph {
    page: u64,
    y: f64,
    text: String,
}

fn layout(name: &str, html: &str) -> Value {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--dump-layout", "-"])
        .arg(&input)
        .arg(dir.join(format!("{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn painted_text(name: &str, html: &str) -> Vec<Paragraph> {
    let dump = layout(name, html);
    let mut paragraphs: Vec<_> = dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .map(|paragraph| Paragraph {
            page: paragraph["page"].as_u64().unwrap(),
            y: paragraph["y"].as_f64().unwrap(),
            text: paragraph["pieces"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|piece| piece["text"].as_str())
                .collect(),
        })
        .collect();
    paragraphs.sort_by(|a, b| a.page.cmp(&b.page).then_with(|| a.y.total_cmp(&b.y)));
    paragraphs
}

#[test]
fn notes_are_numbered_in_document_order_and_painted_at_the_bottom() {
    let paragraphs = painted_text("numbering", r#"<!doctype html>
        <style>
        @page { size: 180px 160px; margin: 10px }
        body, p { margin: 0; font: 12px / 16px sans-serif }
        .note { float: footnote }
        .custom::footnote-call { content: "[" counter(footnote) "]" }
        .custom::footnote-marker { content: counter(footnote) ") " }
        </style>
        <p>Alpha<span class="note">First note</span> ends.</p>
        <p>Beta<span class="note custom">Second note</span> ends.</p>"#);

    let texts: Vec<_> = paragraphs.iter().map(|paragraph| paragraph.text.as_str()).collect();
    assert_eq!(texts, ["Alpha1 ends.", "Beta[2] ends.", "1. First note", "2) Second note"]);
    assert!(paragraphs.iter().all(|paragraph| paragraph.page == 0), "{paragraphs:?}");
    assert!(paragraphs[2].y > paragraphs[1].y + 60.0, "{paragraphs:?}");
    assert!(paragraphs[3].y > paragraphs[2].y, "{paragraphs:?}");
}

#[test]
fn a_note_follows_its_call_when_space_for_it_changes_the_page_break() {
    // All four lines fit on the first page by themselves. With the note they cannot stay
    // together, and the default widows and orphans leave two lines on each page.
    let paragraphs = painted_text("break", r#"<!doctype html>
        <style>
        @page { size: 180px 100px; margin: 10px }
        body, p { margin: 0; font: 12px / 20px sans-serif }
        .note { float: footnote }
        </style>
        <p>First<br>Second<br>Third<br>Fourth<span class="note">Note body</span></p>"#);

    let page_text = |page| -> Vec<&str> {
        paragraphs
            .iter()
            .filter(|paragraph| paragraph.page == page)
            .map(|paragraph| paragraph.text.as_str())
            .collect()
    };
    assert_eq!(page_text(0), ["First\nSecond\n"]);
    assert_eq!(page_text(1), ["Third\nFourth1", "1. Note body"]);
    assert!(page_text(2).is_empty());
}

#[test]
fn the_shared_footnote_area_is_styled_once_and_only_on_pages_with_notes() {
    let dump = layout("area", r#"<!doctype html>
        <style>
        @page {
            size: 200px 180px; margin: 10px;
            @footnote {
                box-sizing: border-box;
                width: 100px;
                margin: 6px auto 4px;
                padding: 8px;
                border-top: 2px solid #123456;
            }
        }
        @page :first { @footnote { background-color: #e0f0d0; } }
        body, p { margin: 0; font: 12px / 16px sans-serif }
        .note { float: footnote }
        .next { break-before: page }
        </style>
        <p>Alpha<span class="note">First note</span></p>
        <p>Beta<span class="note">Second note</span></p>
        <p class="next">A page without notes.</p>"#);

    let areas: Vec<_> = dump["fragment_tree"]["fragments"].as_array().unwrap().iter()
        .filter(|fragment| fragment["kind"] == "footnote_area").collect();
    assert_eq!(areas.len(), 1, "{areas:?}");
    assert_eq!(areas[0]["page"], 0);
    assert_eq!(areas[0]["rect"], serde_json::json!([58.0, 126.0, 84.0, 32.0]));
    assert_eq!(areas[0]["children"].as_array().unwrap().len(), 2);

    let rects = dump["paint"]["rects"].as_array().unwrap();
    for color in [[0x12, 0x34, 0x56, 255], [0xe0, 0xf0, 0xd0, 255]] {
        let color = serde_json::json!(color);
        let matching: Vec<_> = rects.iter().filter(|rect| rect["color"] == color).collect();
        assert_eq!(matching.len(), 1, "{rects:?}");
        assert_eq!(matching[0]["page"], 0);
        assert_eq!(matching[0]["width"], 100);
    }
}

#[test]
fn area_padding_and_border_reserve_room_when_choosing_the_break() {
    let paragraphs = painted_text("area_spacing", r#"<!doctype html>
        <style>
        @page {
            size: 180px 100px; margin: 10px;
            @footnote { padding-top: 6px; border-top: 2px solid black; }
        }
        body, p { margin: 0; font: 12px / 20px sans-serif; widows: 1; orphans: 1; }
        .note { float: footnote }
        </style>
        <p>First<br>Second<br>Third<span class="note">Note body</span></p>"#);

    let pages: Vec<_> = paragraphs.iter().map(|p| (p.page, p.text.as_str())).collect();
    assert_eq!(pages, [(0, "First\nSecond\n"), (1, "Third1"), (1, "1. Note body")]);
}

#[test]
fn max_height_moves_a_second_note_and_its_call_to_the_next_page() {
    let paragraphs = painted_text("area_limit", r#"<!doctype html>
        <style>
        @page { size: 200px 180px; margin: 10px; @footnote { max-height: 20px; } }
        body, p { margin: 0; font: 12px / 16px sans-serif; }
        .note { float: footnote }
        </style>
        <p>Alpha<span class="note">First note</span></p>
        <p>Beta<span class="note">Second note</span></p>"#);

    let pages: Vec<_> = paragraphs.iter().map(|p| (p.page, p.text.as_str())).collect();
    assert_eq!(pages, [(0, "Alpha1"), (0, "1. First note"), (1, "Beta2"), (1, "2. Second note")]);
}

#[test]
fn an_oversized_note_continues_until_its_last_line() {
    let lines = (1..=16).map(|i| format!("Note line {i:02}")).collect::<Vec<_>>().join("<br>");
    let paragraphs = painted_text("continuation", &format!(r#"<!doctype html>
        <style>
        @page {{ size: 180px 110px; margin: 10px;
            @footnote {{ max-height: 40px; border-top: 1px solid black; }} }}
        body, p {{ margin: 0; font: 12px / 16px sans-serif; }}
        .note {{ float: footnote; line-height: 12px; }}
        </style>
        <p>Call<span id="split" class="note">{lines}</span>.</p>"#));

    assert_eq!(paragraphs[0].text, "Call1.");
    assert_eq!(paragraphs[1].page, 0);
    assert!(paragraphs[1].text.starts_with("1. Note line 01"));
    assert!(paragraphs.last().unwrap().page >= 2, "{paragraphs:?}");
    let joined: String = paragraphs[1..].iter().map(|p| p.text.as_str()).collect();
    let expected = format!("1. {}", lines.replace("<br>", "\n"));
    assert_eq!(joined, expected);

    let pdf = read_pdf("continuation");
    let target = named_destination(&pdf, "split");
    let first_page = pdf.split_once("/Kids [ ").unwrap().1.split_once(" R ").unwrap().0;
    assert!(target.starts_with(&format!("{first_page} R /XYZ ")), "{target}");
    assert!(pdf.contains(&format!("/D [ {target} ]")));
}

#[test]
fn a_whole_note_can_wait_until_a_notes_only_page() {
    let paragraphs = painted_text("deferral", r#"<!doctype html>
        <style>
        @page { size: 180px 110px; margin: 10px; @footnote { max-height: 5px; } }
        body, p { margin: 0; font: 12px / 16px sans-serif; }
        .note { float: footnote; }
        </style>
        <p>Call<span class="note">Note body</span>.</p>"#);
    let pages: Vec<_> = paragraphs.iter().map(|p| (p.page, p.text.as_str())).collect();
    assert_eq!(pages, [(0, "Call1."), (1, "1. Note body")]);
}

#[test]
fn a_continuation_reflows_at_the_receiving_pages_width() {
    let words: Vec<_> = (1..=12).map(|i| format!("word{i:02}")).collect();
    let paragraphs = painted_text("continuation_width", &format!(r#"<!doctype html>
        <style>
        @page {{ size: 220px 110px; margin: 10px;
            @footnote {{ width: 160px; max-height: 28px; }} }}
        @page :first {{ @footnote {{ width: 80px; }} }}
        body, p {{ margin: 0; font: 12px / 16px sans-serif; }}
        .note {{ float: footnote; font: 12px / 12px monospace; }}
        </style>
        <p>Call<span class="note">{}</span>.</p>"#, words.join(" ")));

    assert_eq!(paragraphs.iter().map(|p| p.page).collect::<Vec<_>>(), [0, 0, 1]);
    let combined: String = paragraphs[1..].iter().map(|p| p.text.as_str()).collect();
    let rendered: Vec<_> = combined.match_indices("word")
        .map(|(index, _)| &combined[index..index + 6]).collect();
    assert_eq!(rendered, words);
}

#[test]
fn notes_only_pages_follow_the_last_page_of_body_text() {
    let lines = (1..=16).map(|i| format!("Note line {i:02}")).collect::<Vec<_>>().join("<br>");
    let paragraphs = painted_text("body_before_notes_only", &format!(r#"<!doctype html>
        <style>
        @page {{ size: 180px 110px; margin: 10px; @footnote {{ max-height: 28px; }} }}
        body, p {{ margin: 0; font: 12px / 16px sans-serif; }}
        .note {{ float: footnote; line-height: 12px; }}
        .next {{ break-before: page; }}
        </style>
        <p>Call<span class="note">{lines}</span>.</p>
        <p class="next">The next section starts here.</p>"#));

    let next = paragraphs.iter().find(|p| p.text == "The next section starts here.").unwrap();
    assert_eq!(next.page, 1, "{paragraphs:?}");
    assert!(paragraphs.iter().any(|p| p.page == next.page && p.text.contains("Note line 03")), "{paragraphs:?}");
    let ending = paragraphs.iter().find(|p| p.text.contains("Note line 16")).unwrap();
    assert!(ending.page > next.page, "{paragraphs:?}");
}

#[test]
fn a_continuation_gets_the_next_page_when_it_cannot_share_it_with_the_body() {
    let lines = (1..=8).map(|i| format!("Note line {i:02}")).collect::<Vec<_>>().join("<br>");
    let paragraphs = painted_text("consecutive", &format!(r#"<!doctype html>
        <style>
        @page {{ size: 180px 110px; margin: 10px; @footnote {{ max-height: 28px; }} }}
        @page :left {{ @footnote {{ max-height: 5px; }} }}
        body, p {{ margin: 0; font: 12px / 16px sans-serif; }}
        .note {{ float: footnote; line-height: 12px; }}
        .next {{ break-before: page; }}
        </style>
        <p>Call<span class="note">{lines}</span>.</p>
        <p class="next">The next section starts here.</p>"#));

    let pieces: Vec<_> = paragraphs.iter().filter(|p| p.text.contains("Note line")).collect();
    assert_eq!(pieces.iter().map(|p| p.page).collect::<Vec<_>>(), [0, 1], "{paragraphs:?}");
    assert!(pieces[1].text.contains("Note line 08"), "{paragraphs:?}");
    let body = paragraphs.iter().find(|p| p.text == "The next section starts here.").unwrap();
    assert_eq!(body.page, 2, "{paragraphs:?}");
}

#[test]
fn a_right_page_break_preserves_the_requested_side_and_contiguous_notes() {
    let lines = (1..=8).map(|i| format!("Note line {i:02}")).collect::<Vec<_>>().join("<br>");
    let paragraphs = painted_text("consecutive_right", &format!(r#"<!doctype html>
        <style>
        @page {{ size: 180px 110px; margin: 10px; @footnote {{ max-height: 28px; }} }}
        body, p {{ margin: 0; font: 12px / 16px sans-serif; }}
        .note {{ float: footnote; line-height: 12px; }}
        .next {{ break-before: right; }}
        </style>
        <p>Call<span class="note">{lines}</span>.</p>
        <p class="next">The right page starts here.</p>"#));

    let body = paragraphs.iter().find(|p| p.text == "The right page starts here.").unwrap();
    assert_eq!(body.page, 2, "{paragraphs:?}");
    let pieces: Vec<_> = paragraphs.iter().filter(|p| p.text.contains("Note line")).collect();
    assert_eq!(pieces.iter().map(|p| p.page).collect::<Vec<_>>(), [2, 3], "{paragraphs:?}");
    assert!(pieces[1].text.contains("Note line 08"), "{paragraphs:?}");
}

#[test]
fn line_and_block_policy_back_up_to_different_breaks() {
    let document = |policy| format!(r#"<!doctype html>
        <style>
        @page {{ size: 180px 120px; margin: 10px; }}
        body, p {{ margin: 0; font: 12px / 20px sans-serif; widows: 1; orphans: 1; }}
        .before {{ height: 35px; }}
        .note {{ float: footnote; footnote-policy: {policy}; font: 12px / 16px sans-serif; }}
        </style>
        <div class="before">Earlier text</div>
        <p>First line<br>Second line<br>Call<span class="note">Note body<br>Note ending</span>.</p>"#);

    let line = painted_text("policy_line", &document("line"));
    let line: Vec<_> = line.iter().map(|p| (p.page,p.text.as_str())).collect();
    assert_eq!(line, [(0, "Earlier text"), (0, "First line\nSecond line\n"), (1, "Call1."), (1, "1. Note body\nNote ending")]);

    let block = painted_text("policy_block", &document("block"));
    let block: Vec<_> = block.iter().map(|p| (p.page,p.text.as_str())).collect();
    assert_eq!(block, [(0, "Earlier text"), (1, "First line\nSecond line\nCall1."), (1, "1. Note body\nNote ending")]);
}

#[test]
fn block_policy_can_split_a_paragraph_taller_than_the_page() {
    let paragraphs = painted_text("policy_tall_block", r#"<!doctype html>
        <style>
        @page { size: 180px 110px; margin: 10px }
        body, p { margin: 0; font: 12px / 20px sans-serif; widows: 1; orphans: 1 }
        .note { float: footnote; footnote-policy: block; font: 12px / 16px sans-serif }
        </style>
        <p>First<br>Second<br>Third<br>Fourth<br>Fifth<br>Sixth<br>Call<span class="note">Note body</span>.</p>"#);
    assert_eq!(paragraphs[0].page, 0);
    assert!(paragraphs[0].text.starts_with("First"));
    let call = paragraphs.iter().find(|p| p.text.contains("Call1.")).unwrap();
    let note = paragraphs.iter().find(|p| p.text == "1. Note body").unwrap();
    assert_eq!(call.page, note.page);
    assert!(call.page > 0);
}

#[test]
fn line_policy_can_defer_a_note_that_cannot_start_on_a_fresh_body_page() {
    let paragraphs = painted_text("policy_line_fallback", r#"<!doctype html>
        <style>
        @page { size: 180px 110px; margin: 10px; @footnote { max-height: 5px; } }
        body, p { margin: 0; font: 12px / 16px sans-serif }
        .note { float: footnote; footnote-policy: line; }
        </style>
        <p>Call<span class="note">Note body</span>.</p>"#);
    let pages: Vec<_> = paragraphs.iter().map(|p| (p.page, p.text.as_str())).collect();
    assert_eq!(pages, [(0, "Call1."), (1, "1. Note body")]);
}

fn footnote_pdf(name: &str, html: &str) -> String {
    layout(name, html);
    read_pdf(name)
}

fn read_pdf(name: &str) -> String {
    let path = common::tmp_dir(module_path!()).join(format!("{name}.pdf"));
    let pdf = common::expand_object_streams(&std::fs::read(path).unwrap());
    String::from_utf8_lossy(&pdf).into_owned()
}

fn named_destination<'a>(pdf: &'a str, id: &str) -> &'a str {
    let (_, value) = pdf.split_once(&format!("({id}) [ ")).expect("named destination");
    value.split_once(" ]").unwrap().0
}

#[test]
fn visible_calls_link_to_their_notes_by_default() {
    let pdf = footnote_pdf("call_links", r#"<!doctype html>
        <style>
        @page { size: 180px 160px; margin: 10px }
        body, p { margin: 0; font: 12px / 16px sans-serif }
        .note { float: footnote }
        .hidden::footnote-call { content: none }
        </style>
        <p>First<span id="first" class="note">First note</span>.</p>
        <p>Second<span id="second" class="note">Second note</span>.</p>
        <p>Third<span class="note">A note without an ID</span>.</p>
        <p>Hidden<span class="note hidden">A note without a visible call</span>.</p>"#);

    assert_eq!(pdf.matches("/Subtype /Link").count(), 3);
    assert_eq!(pdf.matches("/S /GoTo").count(), 3);
    assert_eq!(pdf.matches("/Type /OBJR").count(), 3);
    let first = named_destination(&pdf, "first");
    let second = named_destination(&pdf, "second");
    assert_ne!(first, second);
    assert!(pdf.contains(&format!("/D [ {first} ]")));
    assert!(pdf.contains(&format!("/D [ {second} ]")));
}

#[test]
fn a_call_links_to_a_deferred_note_on_a_page_with_a_different_height() {
    let pdf = footnote_pdf("deferred_call_link", r#"<!doctype html>
        <style>
        @page { size: 180px 110px; margin: 10px; @footnote { max-height: 5px; } }
        @page :first { size: 180px 130px; }
        body, p { margin: 0; font: 12px / 16px sans-serif; }
        .note { float: footnote; }
        </style>
        <p>Call<span id="deferred" class="note">Note body</span>.</p>"#);

    assert!(pdf.contains("/MediaBox [ 0 0 135 97.5 ]"));
    assert!(pdf.contains("/MediaBox [ 0 0 135 82.5 ]"));
    let pages = pdf.split_once("/Kids [ ").unwrap().1;
    let (_, second) = pages.split_once(" R ").unwrap();
    let (page, _) = second.split_once(" R ").unwrap();
    let target = named_destination(&pdf, "deferred");
    assert!(target.starts_with(&format!("{page} R /XYZ ")), "{target}");
    assert!(pdf.contains(&format!("/D [ {target} ]")));
    assert_eq!(pdf.matches("/S /GoTo").count(), 1);
}

fn column_notes(paragraphs: usize) -> String {
    let body: String = (1..=paragraphs)
        .map(|i| format!(
            "<p>Paragraph {i} text with a call<span class=fn>Note number {i} short.</span> and more filler words to make the paragraph reach a few lines in a column.</p>"
        ))
        .collect();
    format!(
        r#"<!doctype html><style>
        @page {{ size: 300px 300px; margin: 20px }}
        body {{ font: 12px / 16px sans-serif; margin: 0 }}
        p {{ margin: 0 }}
        .fn {{ float: footnote }}
        </style><div style="columns: 2; column-gap: 16px">{body}</div>"#
    )
}

fn page_numbers(paragraphs: &[Paragraph], page: u64, prefix: &str) -> Vec<usize> {
    paragraphs
        .iter()
        .filter(|paragraph| paragraph.page == page)
        .filter_map(|paragraph| {
            let at = paragraph.text.find(prefix)?;
            paragraph.text[at + prefix.len()..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
        })
        .collect()
}

#[test]
fn calls_in_columns_place_their_notes_in_the_footnote_area_of_the_same_page() {
    let paragraphs = painted_text("columns_small", &column_notes(3));
    assert!(paragraphs.iter().all(|paragraph| paragraph.page == 0), "{paragraphs:?}");
    let notes: Vec<_> = paragraphs.iter().filter(|paragraph| paragraph.text.starts_with(|c: char| c.is_ascii_digit())).collect();
    assert_eq!(notes.len(), 3, "{paragraphs:?}");
    let body_bottom = paragraphs
        .iter()
        .filter(|paragraph| paragraph.text.starts_with("Paragraph"))
        .map(|paragraph| paragraph.y)
        .fold(f64::MIN, f64::max);
    assert!(notes.iter().all(|note| note.y > body_bottom), "{paragraphs:?}");
    assert!(notes.windows(2).all(|pair| pair[0].y < pair[1].y), "{paragraphs:?}");
}

#[test]
fn every_note_of_a_call_in_columns_is_on_the_page_of_its_call_when_it_fits() {
    let paragraphs = painted_text("columns_many", &column_notes(40));
    let pages = paragraphs.iter().map(|paragraph| paragraph.page).max().unwrap() + 1;
    assert!(pages > 3, "the container is split across pages");
    let mut all = vec![];
    for page in 0..pages {
        let calls = page_numbers(&paragraphs, page, "Paragraph ");
        let notes = page_numbers(&paragraphs, page, ". Note number ");
        // the note of a paragraph that is cut between two pages is with the page that has the call
        for note in &notes {
            assert!(calls.contains(note), "page {page}: note {note} without its call, calls {calls:?}");
        }
        all.extend(notes);
    }
    all.sort_unstable();
    assert_eq!(all, (1..=40).collect::<Vec<_>>(), "no note is lost or repeated");
}

const TABLE_STYLE: &str = r#"<style>
    @page { size: 300px 300px; margin: 20px }
    body { font: 12px / 16px sans-serif; margin: 0 }
    p { margin: 0 }
    .fn { float: footnote }
    td { padding: 2px; border: 1px solid #888; vertical-align: top }
    table { border-collapse: collapse; width: 100% }
    </style>"#;

fn notes_follow_their_calls(name: &str, html: &str, call_prefix: &str, count: usize) -> u64 {
    let paragraphs = painted_text(name, html);
    let pages = paragraphs.iter().map(|paragraph| paragraph.page).max().unwrap() + 1;
    let mut all = vec![];
    for page in 0..pages {
        let calls = page_numbers(&paragraphs, page, call_prefix);
        let notes = page_numbers(&paragraphs, page, ". Note number ");
        for note in &notes {
            assert!(calls.contains(note), "page {page}: note {note} without its call, calls {calls:?}");
        }
        all.extend(notes);
    }
    all.sort_unstable();
    assert_eq!(all, (1..=count).collect::<Vec<_>>(), "no note is lost or repeated");
    pages
}

#[test]
fn calls_in_table_rows_place_their_notes_on_the_page_of_the_row() {
    let rows: String = (1..=40)
        .map(|i| format!("<tr><td>Row {i} cell<span class=fn>Note number {i} short.</span></td><td>other cell text that wraps a bit</td></tr>"))
        .collect();
    let pages = notes_follow_their_calls("table_rows", &format!("<!doctype html>{TABLE_STYLE}<table>{rows}</table>"), "Row ", 40);
    assert!(pages > 3);
}

#[test]
fn calls_in_a_table_row_that_is_split_over_pages_are_on_the_fragment_of_their_line() {
    let words = |k: usize| (1..24).map(|j| format!("w{k}_{j}")).collect::<Vec<_>>().join(" ");
    let cell: String = (1..=12)
        .map(|i| format!("<p>Para {i} {}<span class=fn>Note number {i} short.</span> end.</p>", words(i)))
        .collect();
    let html = format!("<!doctype html>{TABLE_STYLE}<table><tr><td style='width:70%'>{cell}</td><td>side</td></tr></table>");
    // (the lines of a paragraph can be on two pages, so the calls are not found by the text of
    // the first line: all notes are there once, and the first pages have notes)
    let paragraphs = painted_text("table_split_row", &html);
    let pages = paragraphs.iter().map(|paragraph| paragraph.page).max().unwrap() + 1;
    assert!(pages > 3);
    let mut all = vec![];
    for page in 0..pages {
        let notes = page_numbers(&paragraphs, page, ". Note number ");
        assert!(!notes.is_empty() || page == pages - 1, "page {page} has no note: {paragraphs:?}");
        all.extend(notes);
    }
    all.sort_unstable();
    assert_eq!(all, (1..=12).collect::<Vec<_>>());
}

#[test]
fn calls_in_a_table_in_columns_and_a_nested_table_have_their_notes() {
    let rows: String = (1..=5)
        .map(|i| format!("<tr><td>Row {i}<span class=fn>Note number {i} short.</span></td><td>x</td></tr>"))
        .collect();
    let html = format!(
        "<!doctype html>{TABLE_STYLE}<div style='columns: 2; column-gap: 16px'><p>Intro</p><table>{rows}</table><p>After</p></div>"
    );
    let paragraphs = painted_text("table_in_columns", &html);
    let notes = paragraphs.iter().filter(|paragraph| paragraph.text.contains(". Note number ")).count();
    assert_eq!(notes, 5, "{paragraphs:?}");

    let nested = painted_text("table_nested", &format!(
        "<!doctype html>{TABLE_STYLE}<table><tr><td>Outer<span class=fn>Note number 1 outer.</span>\
         <table><tr><td>Inner<span class=fn>Note number 2 inner.</span></td></tr></table></td></tr></table>"
    ));
    assert_eq!(nested.iter().filter(|paragraph| paragraph.text.contains(". Note number ")).count(), 2, "{nested:?}");
}

#[test]
fn a_call_in_a_repeated_table_header_stays_in_the_text() {
    let paragraphs = painted_text("table_header_call", &format!(
        "<!doctype html>{TABLE_STYLE}<table><thead><tr><th>Head<span class=fn>Note in the header.</span></th></tr></thead>\
         <tbody><tr><td>Body</td></tr></tbody></table>"
    ));
    assert!(paragraphs.iter().any(|paragraph| paragraph.text.contains("Note in the header.") && paragraph.text.starts_with("Head")), "{paragraphs:?}");
}

#[test]
fn calls_in_grid_and_flex_items_place_their_notes_on_the_page_of_the_item() {
    let items: String = (1..=40)
        .map(|i| format!("<div>Item {i} text<span class=fn>Note number {i} short.</span> and a few more words to wrap lines here.</div>"))
        .collect();
    let style = "<style>@page { size: 300px 300px; margin: 20px } .fn { float: footnote } body { font: 12px / 16px sans-serif; margin: 0 } \
                 .g { display: grid; grid-template-columns: 1fr 1fr; gap: 4px } .f { display: flex; flex-direction: column }</style>";
    let grid = notes_follow_their_calls("grid_items", &format!("<!doctype html>{style}<div class=g>{items}</div>"), "Item ", 40);
    assert!(grid > 3);
    let flex = notes_follow_their_calls("flex_items", &format!("<!doctype html>{style}<div class=f>{items}</div>"), "Item ", 40);
    assert!(flex > 3);
}

#[test]
fn calls_in_a_grid_item_that_is_cut_over_pages_are_on_the_page_of_their_line() {
    let cell: String = (1..=12)
        .map(|i| {
            let words: Vec<_> = (1..24).map(|j| format!("w{i}_{j}")).collect();
            format!("<p style='margin:0'>Para {i} {}<span class=fn>Note number {i} short.</span> end.</p>", words.join(" "))
        })
        .collect();
    let html = format!(
        "<!doctype html><style>@page {{ size: 300px 300px; margin: 20px }} .fn {{ float: footnote }} \
         body {{ font: 12px / 16px sans-serif; margin: 0 }} .g {{ display: grid; grid-template-columns: 1fr 1fr }}</style>\
         <div class=g><div>{cell}</div><div>side</div></div>"
    );
    let paragraphs = painted_text("grid_split_item", &html);
    let pages = paragraphs.iter().map(|paragraph| paragraph.page).max().unwrap() + 1;
    assert!(pages > 3);
    let mut all: Vec<usize> = (0..pages).flat_map(|page| page_numbers(&paragraphs, page, ". Note number ")).collect();
    all.sort_unstable();
    assert_eq!(all, (1..=12).collect::<Vec<_>>());
}
