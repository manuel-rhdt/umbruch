use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};

fn plan(html: &str) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let engine = Engine::new(EngineConfig {
        system_fonts: false,
        ..EngineConfig::default()
    })?;
    let doc = Document::new(html.to_owned(), DocumentKind::Html);
    let layout = engine.layout(&doc, &LayoutOptions::default())?;
    let dump: serde_json::Value = serde_json::from_str(&layout.dump_json())?;
    Ok(dump["paint"]["paint_plan"]["pages"].clone())
}

#[test]
fn plans_page_local_decorations_before_paragraphs() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan(
        "<style>@page { size: 160px 100px; margin: 0 } p { margin: 0; height: 100px; background: red }</style><p>First</p><p>Second</p>",
    )?;
    let pages = pages.as_array().unwrap();
    assert_eq!(pages.len(), 2);
    for page in pages {
        let entries = page["entries"].as_array().unwrap();
        assert_eq!(entries[0]["kind"], "page_background");
        assert_eq!(entries[1]["kind"], "canvas_background");
        let paragraph = entries
            .iter()
            .position(|e| e["kind"] == "paragraph")
            .expect("paragraph on page");
        assert!(
            entries[..paragraph]
                .iter()
                .any(|e| e["kind"] == "decoration")
        );
        assert!(
            !entries[paragraph + 1..]
                .iter()
                .any(|e| e["kind"] == "decoration")
        );
        assert!(
            !page["unplanned"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "Paragraph")
        );
    }
    Ok(())
}

#[test]
fn nests_opacity_scopes_around_their_own_content() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan(
        "<div style='opacity: .5; background: red'><div style='opacity: .5; background: blue'>Nested</div></div><p>Outside</p>",
    )?;
    let entries = pages[0]["entries"].as_array().unwrap();
    let mut scopes = Vec::new();
    let mut paragraph_depths = Vec::new();
    for entry in entries {
        match entry["kind"].as_str().unwrap() {
            "begin_scope" => scopes.push(entry["entity"].as_u64().unwrap()),
            "end_scope" => assert_eq!(scopes.pop(), entry["entity"].as_u64()),
            "paragraph" => paragraph_depths.push(scopes.len()),
            _ => {}
        }
    }
    assert!(scopes.is_empty());
    assert!(paragraph_depths.contains(&2), "{entries:?}");
    assert!(paragraph_depths.contains(&0), "{entries:?}");
    Ok(())
}

#[test]
fn plans_list_markers_and_inline_graphics() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan(
        "<ol><li><span style='background:red; text-decoration:underline'>First</span></li></ol>",
    )?;
    let entries = pages[0]["entries"].as_array().unwrap();
    assert!(
        entries.iter().filter(|e| e["kind"] == "paragraph").count() >= 2,
        "{entries:?}"
    );
    assert!(
        entries.iter().any(|e| e["kind"] == "vector_graphics"),
        "{entries:?}"
    );
    let missing = pages[0]["unplanned"].as_array().unwrap();
    assert!(
        !missing
            .iter()
            .any(|e| e["kind"] == "Paragraph" || e["kind"] == "VectorGraphics"),
        "{missing:?}"
    );
    Ok(())
}

#[test]
fn plans_page_local_fragments_of_a_split_box() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan(
        "<style>@page { size: 160px 100px; margin: 0 } body, p { margin: 0 } div { background: red } p { height: 80px }</style><div><p>One</p><p>Two</p><p>Three</p></div>",
    )?;
    let pages = pages.as_array().unwrap();
    assert!(pages.len() >= 2, "{pages:?}");
    let owners_by_page: Vec<std::collections::HashSet<u64>> = pages
        .iter()
        .map(|page| {
            page["entries"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["kind"] == "decoration")
                .map(|e| e["owner"].as_u64().unwrap())
                .collect()
        })
        .collect();
    assert!(
        owners_by_page[0]
            .intersection(&owners_by_page[1])
            .next()
            .is_some(),
        "{pages:?}"
    );
    Ok(())
}

#[test]
fn plans_vector_list_markers() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan("<ul style='list-style-type:circle'><li>First</li></ul>")?;
    let entries = pages[0]["entries"].as_array().unwrap();
    assert!(
        entries.iter().any(|e| e["kind"] == "vector_graphics"),
        "{entries:?}"
    );
    let missing = pages[0]["unplanned"].as_array().unwrap();
    assert!(
        !missing.iter().any(|e| e["kind"] == "VectorGraphics"),
        "{missing:?}"
    );
    Ok(())
}

#[test]
fn plans_page_margin_paragraphs_after_page_content() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan(
        "<style>@page { size: 160px 120px; margin: 20px; @top-center { content: 'header' } }</style><p>Body</p>",
    )?;
    let entries = pages[0]["entries"].as_array().unwrap();
    assert_eq!(entries.last().unwrap()["kind"], "paragraph", "{entries:?}");
    assert!(entries.iter().filter(|e| e["kind"] == "paragraph").count() >= 2);
    let missing = pages[0]["unplanned"].as_array().unwrap();
    assert!(
        !missing.iter().any(|e| e["kind"] == "Paragraph"),
        "{missing:?}"
    );
    Ok(())
}

#[test]
fn records_text_in_inline_block_and_positioned_groups() -> Result<(), Box<dyn std::error::Error>> {
    let pages = plan(
        "<div>before <span style='display:inline-block'>inner</span> after</div><div style='position:absolute'>absolute</div>",
    )?;
    let page = &pages[0];
    let entries = page["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .filter(|entry| entry["kind"] == "paragraph")
            .count()
            >= 3,
        "{entries:?}"
    );
    let missing = page["unplanned"].as_array().unwrap();
    assert!(
        !missing.iter().any(|entry| entry["kind"] == "Paragraph"),
        "{missing:?}"
    );
    Ok(())
}

#[test]
fn accounts_for_repeated_table_header_decorations() -> Result<(), Box<dyn std::error::Error>> {
    let rows: String = (0..14).map(|_| "<tr><td>row</td></tr>").collect();
    let html = format!(
        "<style>@page {{ size: 200px 120px; margin: 0 }} body {{ margin: 0 }} table {{ border-spacing: 0 }} td, th {{ height: 20px; padding: 0 }} th {{ background: red }}</style><table><thead><tr><th>header</th></tr></thead><tbody>{rows}</tbody></table>"
    );
    let pages = plan(&html)?;
    let pages = pages.as_array().unwrap();
    assert!(pages.len() >= 2, "{pages:?}");
    let owners = |page: &serde_json::Value| -> std::collections::HashSet<u64> {
        page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "decoration")
            .filter_map(|e| e["owner"].as_u64())
            .collect()
    };
    assert!(
        owners(&pages[0])
            .intersection(&owners(&pages[1]))
            .next()
            .is_some(),
        "{pages:?}"
    );
    Ok(())
}
