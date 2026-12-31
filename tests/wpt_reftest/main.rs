//! The vendored web-platform-tests reftests: a test and its `<link rel="match" href="...">`
//! reference must look the same.
//!
//! The default viewport is 800 × 600 CSS pixels with zero page margins. Explicit page styles
//! in the documents still apply.
//!
//! Both documents are turned into PDFs, which `pdftoppm` (poppler-utils) rasterizes at 96 dpi, so
//! that a pixel is a CSS pixel; the pages must be the same size and no pixel may differ by more
//! than a little. Following the WPT convention that "red means failure", a test must also not
//! paint pure red that its reference does not paint.
//!
//! Every test is a `#[test]` function of its own, listed in `cases.rs` (see there): `pass` for the
//! tests that pass and `fail` for the known failures, which must keep failing, so that a fix to
//! umbruch shows up as "unexpectedly passes". `cargo test --test wpt_reftest css_lists::` runs
//! the tests of one directory, and `-- --nocapture` says why each known failure fails.

#[path = "../common/mod.rs"]
mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions, RenderOptions};

const VIEWPORT: (f32, f32) = (800.0, 600.0);

/// The tests of the screen whose boxes are higher than the viewport, and the height that they need. They are about something
/// else than pages: a box with nothing in it is on the next page if this one has no room for it, and the boxes of the
/// reference are not one.
const HIGHER: [(&str, f32); 1] = [("css/css-backgrounds/background-size/vector/", 800.0)];

/// The size of the pages of a document that does not say it.
fn page_of(input: &Path) -> (f32, f32) {
    let path = input.to_string_lossy().replace('\\', "/");
    let higher = HIGHER.iter().find(|(directory, _)| path.contains(directory));
    (VIEWPORT.0, higher.map_or(VIEWPORT.1, |&(_, height)| height))
}

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let engine = Engine::new(EngineConfig {
            system_fonts: false,
            font_dirs: vec![wpt_ahem()],
            resource_root: Some(wpt_root()),
        })
        .expect("initialize the WPT rendering engine");
        // (the size of the pages is the one of `page_of`, and the page rules of a document come after both)
        let warnings = engine.set_stylesheet("@page { margin: 0; }", None);
        assert!(warnings.is_empty(), "invalid WPT stylesheet: {warnings:?}");
        engine
    })
}

/// The most that a channel of a pixel may differ for the pixels to be the same.
const FUZZ: u8 = 24;

struct Page {
    width: usize,
    height: usize,
    /// RGB, row by row.
    pixels: Vec<u8>,
}

/// Reads a binary PPM file (what `pdftoppm` writes without an option for another format).
fn read_ppm(mut data: Vec<u8>) -> Result<Page, String> {
    let mut at = 0;
    let mut token = || -> Result<String, String> {
        while at < data.len() && (data[at].is_ascii_whitespace() || data[at] == b'#') {
            if data[at] == b'#' {
                while at < data.len() && data[at] != b'\n' {
                    at += 1;
                }
            } else {
                at += 1;
            }
        }
        let start = at;
        while at < data.len() && !data[at].is_ascii_whitespace() {
            at += 1;
        }
        String::from_utf8(data[start..at].to_vec()).map_err(|e| e.to_string())
    };
    if token()? != "P6" {
        return Err("not a PPM file".into());
    }
    let width: usize = token()?.parse().map_err(|_| "bad width")?;
    let height: usize = token()?.parse().map_err(|_| "bad height")?;
    token()?;
    // one white space separates the header from the pixels (dropped in place, without a copy)
    data.drain(..=at);
    let pixels = data;
    if pixels.len() != width * height * 3 {
        return Err("the PPM file is cut off".into());
    }
    Ok(Page { width, height, pixels })
}

/// Renders the document to a PDF and rasterizes its pages.
fn render(input: &Path) -> Result<Vec<Page>, String> {
    // every rendering has files of its own: the tests run on all cores
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = crate::common::tmp_dir(module_path!()).join("wpt-raster");
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join(format!("{}.pdf", COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let bytes = std::fs::read(input).map_err(|err| format!("{}: {err}", input.display()))?;
    let document = Document {
        source: String::from_utf8_lossy(&bytes).into_owned(),
        kind: if matches!(input.extension().and_then(|ext| ext.to_str()), Some("xht" | "xhtml")) {
            DocumentKind::Xml
        } else {
            DocumentKind::Html
        },
        base_dir: input.parent().map(Path::to_path_buf),
        name: Some(input.display().to_string()),
    };
    let options = RenderOptions {
        layout: LayoutOptions { page: Some(page_of(input)), ..LayoutOptions::default() },
        ..RenderOptions::default()
    };
    let rendered = engine().render(&document, &options).map_err(|err| err.to_string())?;
    std::fs::write(&pdf, rendered.pdf).map_err(|err| format!("{}: {err}", pdf.display()))?;
    let prefix = pdf.with_extension("raster");
    let mut command = std::process::Command::new("pdftoppm");
    command.args(["-r", "96"]).arg(&pdf).arg(&prefix);
    let output = output_within(command, 60)
        .ok_or("pdftoppm took too long (is it installed? it is in poppler-utils)")?;
    if !output.status.success() {
        return Err(format!("pdftoppm failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    // `prefix-1.ppm`, `prefix-2.ppm`, ... (the number has as many digits as the page count needs)
    let name = prefix.file_name().unwrap().to_string_lossy().into_owned();
    let mut files: Vec<PathBuf> = std::fs::read_dir(prefix.parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name().is_some_and(|f| {
                let f = f.to_string_lossy();
                f.starts_with(&format!("{name}-")) && f.ends_with(".ppm")
            })
        })
        .collect();
    files.sort();
    let pages = files
        .iter()
        .map(|file| {
            let page = read_ppm(std::fs::read(file).unwrap());
            std::fs::remove_file(file).ok();
            page
        })
        .collect::<Result<Vec<_>, _>>();
    std::fs::remove_file(&pdf).ok();
    let pages = pages?;
    if pages.is_empty() {
        return Err("no page was rendered".into());
    }
    Ok(pages)
}

/// The tags `name` of a document, from the `<` to the `>`.
fn tags<'a>(source: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    source.match_indices('<').filter_map(move |(start, _)| {
        let tag = &source[start + 1..];
        let rest = tag.get(..name.len()).filter(|found| found.eq_ignore_ascii_case(name)).map(|_| &tag[name.len()..])?;
        rest.starts_with(|c: char| c.is_ascii_whitespace()).then(|| &rest[..rest.find('>').unwrap_or(rest.len())])
    })
}

/// The value of an attribute of a tag, which can be in either kind of quotes or in none.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        let end = rest.find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/').unwrap_or(rest.len());
        let found = &rest[..end];
        rest = rest[end..].trim_ascii_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_ascii_start();
            (value, rest) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => after[1..].split_once(quote).unwrap_or((&after[1..], "")),
                _ => after.split_at(after.find(|c: char| c.is_ascii_whitespace()).unwrap_or(after.len())),
            };
        } else if found.is_empty() {
            return None;
        }
        if found.eq_ignore_ascii_case(name) {
            return Some(value.trim_ascii());
        }
    }
}

/// The `content` of the `<meta name="...">` of a document.
fn meta<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    tags(source, "meta").find(|tag| attribute(tag, "name") == Some(name)).and_then(|tag| attribute(tag, "content"))
}

/// Finds the reference of a test from its `<link rel="match" href="...">`.
fn find_reference(test: &Path) -> Option<PathBuf> {
    let html = std::fs::read_to_string(test).ok()?;
    let link = tags(&html, "link").find(|tag| attribute(tag, "rel") == Some("match"))?;
    let href = attribute(link, "href")?;
    Some(match href.strip_prefix('/') {
        Some(path) => wpt_root().join(path),
        None => test.parent()?.join(href),
    })
}

#[test]
fn attributes_are_read_with_and_without_quotes() {
    let html = "<!DOCTYPE html><linked rel=x><link rel=help href='a b'>\n<LINK  href = c.html rel=match /><meta name=fuzzy content=\"x=0-1; y=2\">";
    let links: Vec<_> = tags(html, "link").map(|tag| (attribute(tag, "rel"), attribute(tag, "href"))).collect();
    assert_eq!(links, [(Some("help"), Some("a b")), (Some("match"), Some("c.html"))]);
    assert_eq!(meta(html, "fuzzy"), Some("x=0-1; y=2"));
    assert_eq!(meta(html, "reftest-pages"), None);
}

fn paints_red(pages: &[Page]) -> bool {
    pages
        .iter()
        .any(|page| page.pixels.chunks(3).any(|p| p[0] >= 250 && p[1] <= 5 && p[2] <= 5))
}

/// Whether there is red in the pages that is close to the red of a failing test (a gradient from red
/// has pixels of it that are not exactly red, with a reference that is rasterized differently).
fn nearly_red(pages: &[Page]) -> bool {
    pages
        .iter()
        .any(|page| page.pixels.chunks(3).any(|p| p[0] >= 240 && p[1] <= 40 && p[2] <= 40))
}

fn is_blank(pages: &[Page]) -> bool {
    pages.iter().all(|page| page.pixels.iter().all(|&channel| channel >= 250))
}

/// Whether the pixel at `index` of `a` is like one of the pixels around it in `b`. The edges of
/// an image are drawn to whole pixels and the edges of a filled rectangle are antialiased, so the
/// same box can still differ by a pixel at a fractional position within the viewport.
fn matches_nearby(a: &Page, b: &Page, index: usize, fuzz: u8) -> bool {
    let (x, y) = ((index % a.width) as isize, (index / a.width) as isize);
    let pixel = &a.pixels[index * 3..index * 3 + 3];
    for dy in -1..=1isize {
        for dx in -1..=1isize {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= b.width as isize || ny >= b.height as isize {
                continue;
            }
            let at = (ny as usize * b.width + nx as usize) * 3;
            if pixel.iter().zip(&b.pixels[at..at + 3]).all(|(p, q)| p.abs_diff(*q) <= fuzz) {
                return true;
            }
        }
    }
    false
}

/// What the test allows to differ, from `<meta name="fuzzy" content="maxDifference=0-52;
/// totalPixels=0-8250">`: the most that a channel may differ and the number of pixels that may.
/// (A value for one reference only, `ref.html:maxDifference=...`, is for the reference of the
/// test, so it counts.)
fn fuzzy(test: &Path) -> (u8, usize) {
    let source = std::fs::read_to_string(test).unwrap_or_default();
    let Some(content) = meta(&source, "fuzzy") else { return (FUZZ, 0) };
    let upper = |key: &str| -> Option<usize> {
        let value = content.split(key).nth(1)?.trim_start_matches('=');
        let range: String = value.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
        range.rsplit('-').next()?.parse().ok()
    };
    (
        upper("maxDifference").map_or(FUZZ, |max| (max.min(255) as u8).max(FUZZ)),
        upper("totalPixels").unwrap_or(0),
    )
}

/// The pages of the test that are compared with the reference, from `<meta name="reftest-pages"
/// content="2">` (page numbers from 1, separated by commas): a test of fragmentation that has
/// more pages than the part that it is about, whose reference is just that part.
fn reftest_pages(test: &Path) -> Option<Vec<usize>> {
    let source = std::fs::read_to_string(test).ok()?;
    let content = meta(&source, "reftest-pages")?;
    let pages: Vec<usize> = content.split(',').filter_map(|page| page.trim().parse().ok()).collect();
    (!pages.is_empty()).then_some(pages)
}

fn run_reftest(test: &Path, expected: &Result<Vec<Page>, String>) -> Result<(), String> {
    let (fuzz, allowed) = fuzzy(test);
    let mut actual = render(test)?;
    if let Some(pages) = reftest_pages(test) {
        let mut all: Vec<Option<Page>> = std::mem::take(&mut actual).into_iter().map(Some).collect();
        let count = all.len();
        for number in pages {
            let page = all
                .get_mut(number.wrapping_sub(1))
                .and_then(Option::take)
                .ok_or_else(|| format!("the test has no page {number} ({count} pages)"))?;
            actual.push(page);
        }
    }
    let expected = expected.as_ref().map_err(|why| format!("the reference: {}", why))?;

    // Pages that are pixel for pixel the same (nearly all the tests that pass) need none of the
    // slow per-pixel checks below: red in the test is then red in the reference too.
    if actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(a, b)| (a.width, a.height) == (b.width, b.height) && a.pixels == b.pixels)
    {
        return if is_blank(&actual) { Err("nothing was painted, the comparison is vacuous".into()) } else { Ok(()) };
    }

    // (red is what the tests of the WPT show when they fail, unless the reference has it too, like the
    // gradients that start with red: then the pixels decide)
    if paints_red(&actual) && !nearly_red(expected) {
        return Err("paints red".into());
    }
    if is_blank(&actual) && is_blank(expected) {
        return Err("nothing was painted, the comparison is vacuous".into());
    }
    if actual.len() != expected.len() {
        return Err(format!("{} pages, the reference has {}", actual.len(), expected.len()));
    }
    for (number, (a, b)) in actual.iter().zip(expected).enumerate() {
        if (a.width, a.height) != (b.width, b.height) {
            return Err(format!(
                "page {} is {}x{} pixels, the reference's {}x{}",
                number + 1,
                a.width,
                a.height,
                b.width,
                b.height
            ));
        }
        let mut differing = 0;
        let (mut left, mut top, mut right, mut bottom) = (usize::MAX, usize::MAX, 0, 0);
        for (index, (p, q)) in a.pixels.chunks(3).zip(b.pixels.chunks(3)).enumerate() {
            if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > fuzz)
                && !matches_nearby(a, b, index, fuzz)
                && !matches_nearby(b, a, index, fuzz)
            {
                differing += 1;
                let (x, y) = (index % a.width, index / a.width);
                (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
            }
        }
        if differing > allowed {
            return Err(format!(
                "page {} differs in {} pixels, within x {}..{} and y {}..{}",
                number + 1,
                differing,
                left,
                right,
                top,
                bottom
            ));
        }
    }
    Ok(())
}


// ---------------------------------------------------------------------------------------------
// The tests

/// A reference, with the pixels deflated: many tests share a reference, and the rasterized pages
/// (about 2.7 MB each, nearly all white) of all the references would take gigabytes.
struct Packed {
    width: usize,
    height: usize,
    deflated: Vec<u8>,
}

fn pack(page: &Page) -> Packed {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&page.pixels).unwrap();
    Packed { width: page.width, height: page.height, deflated: encoder.finish().unwrap() }
}

fn unpack(packed: &Packed) -> Page {
    use std::io::Read;
    let mut pixels = Vec::with_capacity(packed.width * packed.height * 3);
    flate2::read::ZlibDecoder::new(&packed.deflated[..]).read_to_end(&mut pixels).unwrap();
    Page { width: packed.width, height: packed.height, pixels }
}

/// The rasterized pages of a reference. A reference that several tests have is rendered once,
/// whichever test asks first (the others wait for it).
fn reference(path: &Path) -> Result<Vec<Page>, String> {
    type Cell = std::sync::Arc<std::sync::OnceLock<Result<Vec<Packed>, String>>>;
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, Cell>>> = std::sync::Mutex::new(None);
    let cell: Cell = CACHE.lock().unwrap().get_or_insert_with(Default::default).entry(path.to_path_buf()).or_default().clone();
    match cell.get_or_init(|| render(path).map(|pages| pages.iter().map(pack).collect())) {
        Ok(packed) => Ok(packed.iter().map(unpack).collect()),
        Err(why) => Err(why.clone()),
    }
}

/// Runs the test at `name` (its path relative to `tests/wpt`): `Err` says why it differs from its
/// reference.
fn check(name: &str) -> Result<(), String> {
    let test = wpt_root().join(name);
    let reference_path = find_reference(&test).ok_or("it has no <link rel=\"match\">")?;
    run_reftest(&test, &reference(&reference_path))
}

fn expect_pass(name: &str) {
    if let Err(why) = check(name) {
        panic!("{why}");
    }
}

/// A known failure: it must keep failing. `known` says why, if somebody found out.
fn expect_fail(name: &str, known: &str) {
    match check(name) {
        Ok(()) => panic!(
            "it passes now: change `fail` to `pass` for {name} in tests/wpt_reftest/cases.rs{}",
            if known.is_empty() { String::new() } else { format!(" (it was known to fail because: {known})") }
        ),
        // (shown with `--nocapture`)
        Err(why) => eprintln!("known failure: {why}{}", if known.is_empty() { String::new() } else { format!(" [{known}]") }),
    }
}

/// Makes a test function of every entry: `pass name;` for a test that passes, and
/// `fail name, r#"reason"#;` for a known failure (the reason is optional). `embedded_pass` and
/// `embedded_fail` are the same for tests that are only run with the `embedded-fonts` feature. The path of the test is
/// not written: it comes from the modules that the entry is in and from its name (`path_of`).
macro_rules! reftests {
    (@one pass $name:ident) => {
        #[test]
        fn $name() {
            crate::expect_pass(&crate::path_of(module_path!(), stringify!($name)))
        }
    };
    // `embedded_pass` and `embedded_fail`: the test lays out text of a script that no font but the
    // fallback fonts of the `embedded-fonts` feature has (and names no font), so it is only
    // checked with the feature (the crate on crates.io does not have it)
    (@one embedded_pass $name:ident) => {
        #[test]
        #[cfg_attr(not(feature = "embedded-fonts"), ignore = "needs the fallback fonts of the `embedded-fonts` feature")]
        fn $name() {
            crate::expect_pass(&crate::path_of(module_path!(), stringify!($name)))
        }
    };
    (@one embedded_fail $name:ident) => {
        #[test]
        #[cfg_attr(not(feature = "embedded-fonts"), ignore = "needs the fallback fonts of the `embedded-fonts` feature")]
        fn $name() {
            crate::expect_fail(&crate::path_of(module_path!(), stringify!($name)), "")
        }
    };
    (@one embedded_fail $name:ident $why:literal) => {
        #[test]
        #[cfg_attr(not(feature = "embedded-fonts"), ignore = "needs the fallback fonts of the `embedded-fonts` feature")]
        fn $name() {
            crate::expect_fail(&crate::path_of(module_path!(), stringify!($name)), $why)
        }
    };
    (@one fail $name:ident) => {
        #[test]
        fn $name() {
            crate::expect_fail(&crate::path_of(module_path!(), stringify!($name)), "")
        }
    };
    (@one fail $name:ident $why:literal) => {
        #[test]
        fn $name() {
            crate::expect_fail(&crate::path_of(module_path!(), stringify!($name)), $why)
        }
    };
    ($($kind:ident $name:ident $(, $why:literal)?;)*) => {
        $(reftests!(@one $kind $name $($why)?);)*
    };
}

/// The path of a test (relative to `tests/wpt`) from the path of the module of its entry in
/// `cases.rs` and from its name: `css::css_lists` and `counters_001_html` are
/// `css/css-lists/counters-001.html`. The names are what `identifier` makes of the names of
/// the files, which loses the `-`, the `.` and the case, so the files of the directories are
/// looked at: the one with that name is the test.
fn path_of(module: &str, name: &str) -> String {
    let directories: Vec<&str> = module.split("::").skip_while(|part| *part != "cases").skip(1).collect();
    resolve(&directories, name).unwrap_or_else(|why| panic!("{why}"))
}

fn resolve(directories: &[&str], name: &str) -> Result<String, String> {
    /// The entries of a directory: (the name as an identifier, whether it is a directory, the name).
    type Listing = std::sync::Arc<Vec<(String, bool, String)>>;
    fn listing(dir: &Path) -> Listing {
        static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, Listing>>> = std::sync::Mutex::new(None);
        let mut cache = CACHE.lock().unwrap();
        cache
            .get_or_insert_with(Default::default)
            .entry(dir.to_path_buf())
            .or_insert_with(|| {
                let mut entries = vec![];
                for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let file_name = entry.file_name().to_string_lossy().into_owned();
                    let is_dir = entry.path().is_dir();
                    entries.push((identifier(&file_name.replace('.', "_")), is_dir, file_name));
                }
                std::sync::Arc::new(entries)
            })
            .clone()
    }
    let mut relative = String::new();
    let mut dir = wpt_root();
    for (depth, wanted) in directories.iter().chain(std::iter::once(&name)).enumerate() {
        let is_last = depth == directories.len();
        let found: Vec<_> = listing(&dir)
            .iter()
            .filter(|(id, is_dir, _)| id == wanted && *is_dir != is_last)
            .map(|(_, _, file_name)| file_name.clone())
            .collect();
        let [file_name] = &found[..] else {
            return Err(format!(
                "{} directory or test `{wanted}` in {} (the names in tests/wpt_reftest/cases.rs come from the files: write it again)",
                if found.is_empty() { "there is no" } else { "there are several files for the" },
                dir.display()
            ));
        };
        relative.push_str(file_name);
        if !is_last {
            relative.push('/');
            dir = dir.join(file_name);
        }
    }
    Ok(relative)
}

mod cases;

// ---------------------------------------------------------------------------------------------
// The list of the tests: checking it and writing it again

/// The reftests that are run, as paths relative to `tests/wpt`, sorted: the ones with a reference,
/// unless they use what `unsupported.txt` lists.
fn runnable() -> Vec<String> {
    let mut tests = Vec::new();
    collect_tests(&wpt_root(), &mut tests);
    let mut names: Vec<String> = tests
        .iter()
        .filter(|test| {
            let is_reference = test.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.ends_with("-ref"));
            !is_reference
        })
        .filter_map(|test| Some((test, find_reference(test)?)))
        .filter(|(test, reference)| unsupported_feature(&[test, reference]).is_none())
        .map(|(test, _)| test_name(test))
        .collect();
    names.sort();
    names
}

/// What `cases.rs` says: for every test (by its path) whether it is a known failure, and its reason,
/// if it has one, and whether it is only run with the `embedded-fonts` feature; and the entries whose name does not give a test.
fn listed(source: &str) -> (std::collections::BTreeMap<String, (bool, Option<String>, bool)>, Vec<String>) {
    let mut found = std::collections::BTreeMap::new();
    let mut unresolved = vec![];
    // the modules that the line is in (the blocks of entries are `reftests! {`, which are no module)
    let mut modules: Vec<Option<&str>> = vec![];
    let mut lines = source.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        if line == "}" {
            modules.pop();
        } else if let Some(name) = line.strip_prefix("mod ").and_then(|rest| rest.strip_suffix(" {")) {
            modules.push(Some(name));
        } else if line.ends_with('{') {
            modules.push(None);
        }
        let (known_failure, embedded, rest) = match (
            line.strip_prefix("fail "),
            line.strip_prefix("pass "),
            line.strip_prefix("embedded_fail "),
            line.strip_prefix("embedded_pass "),
        ) {
            (Some(rest), ..) => (true, false, rest),
            (_, Some(rest), ..) => (false, false, rest),
            (_, _, Some(rest), _) => (true, true, rest),
            (_, _, _, Some(rest)) => (false, true, rest),
            _ => continue,
        };
        let name = rest.trim_end_matches([';', ',']);
        let mut reason = None;
        if rest.ends_with(',') {
            if let Some(text) = lines.peek().and_then(|next| next.strip_prefix("r#\"")).and_then(|t| t.strip_suffix("\"#;")) {
                reason = Some(text.to_string());
                lines.next();
            }
        }
        let directories: Vec<&str> = modules.iter().flatten().copied().collect();
        match resolve(&directories, name) {
            Ok(path) => {
                found.insert(path, (known_failure, reason, embedded));
            }
            Err(why) => unresolved.push(why),
        }
    }
    (found, unresolved)
}

/// A directory or file name as the name of a module or function.
fn identifier(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
        "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
        "self", "static", "struct", "super", "trait", "true", "try", "type", "unsafe", "use", "where", "while",
        // reserved for later
        "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield",
    ];
    let mut id: String =
        name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if id.starts_with(|c: char| c.is_ascii_digit()) || KEYWORDS.contains(&id.as_str()) {
        id.insert(0, '_');
    }
    id
}

/// The directories as modules, with the tests of a directory in the module of the directory.
#[derive(Default)]
struct Directory {
    directories: std::collections::BTreeMap<String, Directory>,
    /// (the path, whether it is a known failure, and why, and whether it needs the fonts of the
    /// `embedded-fonts` feature)
    tests: Vec<(String, bool, Option<String>, bool)>,
}

impl Directory {
    fn write(&self, out: &mut String, depth: usize) {
        let indent = "    ".repeat(depth);
        let mut taken = std::collections::BTreeSet::new();
        // (two files that give the same name could not be told apart: `path_of` looks at the files)
        let mut unique = |name: String| {
            assert!(taken.insert(name.clone()), "two tests of a directory are named {name}: rename one of the files");
            name
        };
        if !self.tests.is_empty() {
            out.push_str(&format!("{indent}reftests! {{\n"));
            for (path, known_failure, reason, embedded) in &self.tests {
                let file = path.rsplit('/').next().unwrap();
                let kind = match (embedded, known_failure) {
                    (false, true) => "fail",
                    (false, false) => "pass",
                    (true, true) => "embedded_fail",
                    (true, false) => "embedded_pass",
                };
                let name = unique(identifier(&file.replace('.', "_")));
                match reason {
                    Some(reason) => out.push_str(&format!("{indent}    {kind} {name},\n{indent}        r#\"{reason}\"#;\n")),
                    None => out.push_str(&format!("{indent}    {kind} {name};\n")),
                }
            }
            out.push_str(&format!("{indent}}}\n"));
        }
        let mut modules = std::collections::BTreeSet::new();
        for (directory, contents) in &self.directories {
            let name = identifier(directory);
            assert!(modules.insert(name.clone()), "two directories are named {name}: rename one");
            out.push_str(&format!("{indent}mod {name} {{\n"));
            contents.write(out, depth + 1);
            out.push_str(&format!("{indent}}}\n"));
        }
    }
}

#[test]
fn every_vendored_reftest_is_listed() {
    // (with `WPT_ROOT` the tests are those of another directory, which `cases.rs` does not know)
    if std::env::var_os("WPT_ROOT").is_some() {
        return;
    }
    let (listed, unresolved) = listed(include_str!("cases.rs"));
    assert!(unresolved.is_empty(), "entries of tests/wpt_reftest/cases.rs that are no test (write it again with `cargo test --test wpt_reftest -- --ignored regenerate_cases`):\n{}", unresolved.join("\n"));
    let runnable = runnable();
    let missing: Vec<&String> = runnable.iter().filter(|name| !listed.contains_key(*name)).collect();
    let stale: Vec<&String> = listed.keys().filter(|name| runnable.binary_search(name).is_err()).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "tests/wpt_reftest/cases.rs and tests/wpt do not agree; write the list again with\n    \
         cargo test --test wpt_reftest -- --ignored regenerate_cases\n\
         not in the list ({}): {:?}\nin the list, but not run (deleted, or it needs an unsupported feature) ({}): {:?}",
        missing.len(),
        missing,
        stale.len(),
        stale
    );
}

/// Runs every test and writes `cases.rs` again from what they do: new tests are added, deleted ones
/// go, a test that passes becomes `pass`, one that fails `fail`. The reasons that were written by
/// hand stay with the failures that they are for.
#[test]
#[ignore = "writes tests/wpt_reftest/cases.rs: `cargo test --test wpt_reftest -- --ignored regenerate_cases`"]
fn regenerate_cases() {
    let (old, _) = listed(include_str!("cases.rs"));
    let names = runnable();
    let results = par_map(&names, |name| check(name));
    let mut root = Directory::default();
    for (name, result) in names.iter().zip(&results) {
        // a test that needs the fonts of the feature keeps its mark, and without the feature
        // what the list says of it (the run says nothing)
        let embedded = old.get(name).is_some_and(|(_, _, embedded)| *embedded);
        let failing = match old.get(name) {
            Some((known_failure, _, true)) if !cfg!(feature = "embedded-fonts") => *known_failure,
            _ => result.is_err(),
        };
        let reason = old.get(name).and_then(|(_, reason, _)| reason.clone()).filter(|_| failing);
        if let Some(reason) = &reason {
            assert!(!reason.contains("\"#"), "the reason of {name} has a quote and a # in it");
        }
        assert!(!name.contains('"') && !name.contains('\\'), "{name} cannot be written in a string");
        let mut directory = &mut root;
        let parts: Vec<&str> = name.split('/').collect();
        for part in &parts[..parts.len() - 1] {
            directory = directory.directories.entry(part.to_string()).or_default();
        }
        directory.tests.push((name.clone(), failing, reason, embedded));
    }
    let mut out = String::from(
        "// The reftests: `pass` for a test that passes, `fail` for a known failure (which must keep failing).\n\
         // `embedded_pass` and `embedded_fail` are the same for a test that is only run with the\n\
         // `embedded-fonts` feature, because it has text that only the fallback fonts of the feature\n\
         // can draw and names no font: written by hand, and kept when the list is written again.\n\
         // Written by `cargo test --test wpt_reftest -- --ignored regenerate_cases` from the tests in\n\
         // tests/wpt (without `unsupported.txt`'s), with what they do now. What to edit by hand: the reasons\n\
         // of the failures, `r#\"...\"#` below the name of a `fail` (they stay when the list is written again).\n\n",
    );
    root.write(&mut out, 0);
    std::fs::write(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt_reftest/cases.rs"), out).unwrap();
    let failing = results.iter().filter(|r| r.is_err()).count();
    eprintln!("{} tests, {} of them known failures", names.len(), failing);
}
