mod common;

use serde_json::Value;

fn render(name: &str, html: &str) -> (Value, String) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let input = dir.join(format!("fragments-{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "umbruch::paint_coverage=debug")
        .args(["--no-system-fonts", "--dump-layout", "-"])
        .arg(input)
        .arg(dir.join(format!("fragments-{name}.pdf")))
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    let dump: Value = serde_json::from_slice(&output.stdout).unwrap();
    (dump["fragment_tree"].clone(), stderr)
}

fn assert_complete_coverage(stderr: &str, pages: usize) {
    let reports: Vec<_> = stderr
        .lines()
        .filter(|line| line.contains("emitted paintables"))
        .collect();
    assert_eq!(reports.len(), pages, "{stderr}");
    assert!(
        reports
            .iter()
            .all(|line| line.ends_with("0 missing, 0 duplicated")),
        "{stderr}"
    );
}

#[test]
fn hoisted_boxes_keep_box_parent_and_containing_block_separate() {
    let (tree, log) = render(
        "hoisted",
        r#"
        <div style="position: relative">
          <section>
            Before <span style="display: inline-block"><b>Inline block</b></span>
            <div style="position: absolute; background: red">Positioned</div>
          </section>
        </div>
    "#,
    );
    let fragments = tree["fragments"].as_array().unwrap();
    let hoisted = fragments
        .iter()
        .find(|fragment| fragment["containing_block"].is_number())
        .expect("out-of-flow fragment");
    let block = &fragments[hoisted["containing_block"].as_u64().unwrap() as usize];
    assert_ne!(hoisted["box_parent"], block["source"], "{hoisted}");
    assert!(
        fragments.iter().any(|fragment| {
            fragment["kind"] == "box"
                && fragment["parent"]
                    .as_u64()
                    .is_some_and(|parent| fragments[parent as usize]["kind"] == "line")
        }),
        "{tree}"
    );
    assert_complete_coverage(&log, 1);
}

#[test]
fn repeated_header_cells_have_distinct_occurrences_and_decorations() {
    let rows = "<tr><td>Row</td></tr>".repeat(14);
    let (tree, log) = render(
        "repeated",
        &format!(
            r#"
        <style>
          @page {{ size: 200px 120px; margin: 0 }}
          body {{ margin: 0 }}
          table {{ border-spacing: 0 }}
          th, td {{ height: 20px; padding: 0 }}
          th {{ background: red }}
        </style>
        <table><thead><tr><th>Header</th></tr></thead><tbody>{rows}</tbody></table>
    "#
        ),
    );
    let fragments = tree["fragments"].as_array().unwrap();
    let repeated = fragments
        .iter()
        .find(|fragment| fragment["repeated"] == true && fragment["decoration"].is_number())
        .expect("repeated header with a decoration");
    let first = fragments
        .iter()
        .find(|fragment| {
            fragment["source"] == repeated["source"]
                && fragment["repeated"] == false
                && fragment["decoration"].is_number()
        })
        .expect("original header");
    assert_ne!(first["page"], repeated["page"]);
    assert_ne!(first["decoration"], repeated["decoration"]);
    assert_complete_coverage(&log, tree["pages"].as_array().unwrap().len());
}
