//! Runs the vendored web-platform-tests layout tests (`checkLayout`) through
//! `umbruch --check-layout`.

mod common;

use common::*;

#[test]
fn wpt_layout_checks() {
    let known_failures = read_expectations("expectations.txt");

    let mut tests = Vec::new();
    collect_tests(&wpt_root(), &mut tests);
    // reftests and umbruch's own files live next to the checkLayout tests
    tests.retain(|t| std::fs::read_to_string(t).map_or(false, |s| s.contains("data-expected-")));
    tests.sort();
    // the tests that need what umbruch does not implement on purpose are not run
    let before = tests.len();
    tests.retain(|test| unsupported_feature(&[test]).is_none());
    eprintln!("{} layout tests need unsupported features (tests/wpt/unsupported.txt) and are skipped", before - tests.len());
    assert!(
        !tests.is_empty(),
        "no WPT layout tests found in {}",
        wpt_root().display()
    );

    let results = par_map(&tests, |test| {
        let mut command = common::umbruch().unwrap();
        command
            .arg(format!("--font-dir={}", common::wpt_fonts().display()))
            .arg(format!("--resource-root={}", wpt_root().display()))
            .arg("--check-layout")
            .arg(test)
            .arg(pdf_path(test));
        match output_within(command, 30) {
            Some(output) if output.status.success() => Ok(()),
            Some(output) => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
            None => Err("umbruch took too long".to_owned()),
        }
    });
    if update_expectations() {
        let failing = tests
            .iter()
            .zip(&results)
            .filter(|(_, result)| result.is_err())
            .map(|(test, _)| test_name(test))
            .collect();
        write_expectations("expectations.txt", &failing);
        return;
    }
    let mut problems = stale_expectations(&known_failures);
    for (test, result) in tests.iter().zip(results) {
        let name = test_name(test);
        match (result, known_failures.contains(&name)) {
            (Ok(()), false) | (Err(_), true) => {}
            (Err(why), false) => problems.push(format!("FAIL {}\n{}", name, why)),
            (Ok(()), true) => problems.push(format!(
                "UNEXPECTED PASS {} (remove it from tests/wpt/expectations.txt)",
                name
            )),
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// Counts the vendored tests that pass and the ones that do not, by area (the directory in
/// `tests/wpt/css`), from what the lists of known failures say (the other tests check that they
/// are right): the layout tests are the ones of `expectations.txt`, the reftests the ones of
/// `tests/wpt_reftest/cases.rs`. The tests that use what `unsupported.txt` lists are left out
/// of both (they are not run), and so are not in the total. Writes JSON to the file of
/// `WPT_SUMMARY`, and a table to the one of `GITHUB_STEP_SUMMARY` (the page of a workflow run).
///
/// `cargo test --test wpt -- --ignored write_wpt_summary` (the badge in the README reads it).
#[test]
#[ignore = "writes the summary of the results; see its documentation"]
fn write_wpt_summary() {
    use std::collections::BTreeMap;
    // area -> (passing, total) of the layout tests and of the reftests
    let mut areas: BTreeMap<String, [(usize, usize); 2]> = BTreeMap::new();

    let known_failures = read_expectations("expectations.txt");
    let mut tests = Vec::new();
    collect_tests(&wpt_root(), &mut tests);
    tests.retain(|t| std::fs::read_to_string(t).map_or(false, |s| s.contains("data-expected-")));
    let found = tests.len();
    tests.retain(|test| unsupported_feature(&[test]).is_none());
    let skipped_layout = found - tests.len();
    // (only the ones of web-platform-tests count)
    for test in &tests {
        let name = test_name(test);
        // (`css/<area>/...`; the files in the root are not from web-platform-tests)
        let Some(("css", rest)) = name.split_once('/') else { continue };
        let area = rest.split('/').next().unwrap_or_default().to_lowercase();
        let entry = &mut areas.entry(area).or_default()[0];
        entry.1 += 1;
        entry.0 += usize::from(!known_failures.contains(&name));
    }

    // the reftests: `mod css { mod <area> { mod <group> { reftests! { pass <name>; fail <name>; ...
    let cases = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt_reftest/cases.rs"))
        .expect("tests/wpt_reftest/cases.rs");
    let mut area = String::new();
    for line in cases.lines() {
        let indent = line.len() - line.trim_start().len();
        let text = line.trim();
        if indent == 4 && text.starts_with("mod ") && text.ends_with('{') {
            area = text["mod ".len()..text.len() - 1].trim().replace('_', "-");
            continue;
        }
        let (verdict, rest) = text.split_once(' ').unwrap_or_default();
        let is_case = matches!(verdict, "pass" | "fail")
            && rest.ends_with([';', ','])
            && rest[..rest.len() - 1].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if is_case && !area.is_empty() {
            let entry = &mut areas.entry(area.clone()).or_default()[1];
            entry.1 += 1;
            entry.0 += usize::from(verdict == "pass");
        }
    }

    let sum = |index: usize| -> (usize, usize) {
        areas.values().fold((0, 0), |(passing, total), counts| (passing + counts[index].0, total + counts[index].1))
    };
    let (layout, reftests) = (sum(0), sum(1));
    let (passing, total) = (layout.0 + reftests.0, layout.1 + reftests.1);
    let percent = |passing: usize, total: usize| if total == 0 { 0.0 } else { 100.0 * passing as f64 / total as f64 };
    let thousands = |n: usize| {
        let digits = n.to_string();
        let mut out = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index) % 3 == 0 {
                out.push(',');
            }
            out.push(digit);
        }
        out
    };

    let mut json = format!(
        "{{\n  \"summary\": \"{} of {} ({:.0}%)\",\n  \"passing\": {passing},\n  \"total\": {total},\n  \
         \"percent\": {:.1},\n  \"layout\": {{\"passing\": {}, \"total\": {}}},\n  \"reftests\": {{\"passing\": {}, \"total\": {}}},\n  \
         \"skipped_layout_tests\": {skipped_layout},\n  \"areas\": {{\n",
        thousands(passing),
        thousands(total),
        percent(passing, total),
        percent(passing, total),
        layout.0,
        layout.1,
        reftests.0,
        reftests.1,
    );
    let rows: Vec<String> = areas
        .iter()
        .map(|(name, counts)| {
            let (area_passing, area_total) = (counts[0].0 + counts[1].0, counts[0].1 + counts[1].1);
            format!("    \"{name}\": {{\"passing\": {area_passing}, \"total\": {area_total}}}")
        })
        .collect();
    json.push_str(&rows.join(",\n"));
    json.push_str("\n  }\n}\n");
    println!("{json}");
    if let Some(path) = std::env::var_os("WPT_SUMMARY").filter(|path| !path.is_empty()) {
        std::fs::write(&path, &json).unwrap();
    }
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY").filter(|path| !path.is_empty()) {
        use std::io::Write;
        let mut table = format!(
            "### Web platform tests\n\n{} of {} pass ({:.1}%): layout tests {}/{}, reftests {}/{}. \
             {skipped_layout} layout tests that use unsupported CSS are not counted.\n\n| area | passing | total | |\n|---|--:|--:|--:|\n",
            thousands(passing),
            thousands(total),
            percent(passing, total),
            layout.0,
            layout.1,
            reftests.0,
            reftests.1,
        );
        for (name, counts) in &areas {
            let (area_passing, area_total) = (counts[0].0 + counts[1].0, counts[0].1 + counts[1].1);
            table.push_str(&format!("| {name} | {area_passing} | {area_total} | {:.0}% |\n", percent(area_passing, area_total)));
        }
        let mut file = std::fs::OpenOptions::new().append(true).create(true).open(path).unwrap();
        file.write_all(table.as_bytes()).unwrap();
    }
}
