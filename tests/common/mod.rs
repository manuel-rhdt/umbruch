//! Helpers shared by the integration tests.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The directory with the web-platform-tests: `tests/wpt`, or the one that the environment
/// variable `WPT_ROOT` names (to try a larger copy of the tests without vendoring it).
pub fn wpt_root() -> PathBuf {
    std::env::var_os("WPT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt"))
}

/// The fonts that the tests use (Ahem): always the vendored ones.
pub fn wpt_fonts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt/fonts")
}

/// The Ahem font as a file: the font that the WPT runners load, and not the fonts next to it
/// (the Noto Sans CJK subsets of `fonts/noto/cjk` are for the `@font-face` rules of the tests, and
/// as installed fonts they would be the fallback of every test with CJK text).
pub fn wpt_ahem() -> PathBuf {
    wpt_fonts().join("Ahem.ttf")
}

/// Where the lists of known failures are.
fn expectations_path(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt").join(file)
}

/// Whether the runners write the lists of known failures from what they find
/// (`WPT_UPDATE_EXPECTATIONS=1`) instead of comparing with them.
pub fn update_expectations() -> bool {
    std::env::var_os("WPT_UPDATE_EXPECTATIONS").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Writes the list of known failures: the header (the comment lines at the start of the file)
/// is kept.
pub fn write_expectations(file: &str, failing: &BTreeSet<String>) {
    let path = expectations_path(file);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    // the header is the comment up to the first empty line
    let keep: Vec<&str> = old.lines().collect();
    let header_len = keep.iter().position(|line| line.trim().is_empty()).map_or(keep.len(), |at| at + 1);
    let mut out: String = keep[..header_len].iter().map(|line| format!("{}\n", line)).collect();
    // (the reasons that were written by hand stay where the entries they are for are)
    let mut reasons = String::new();
    let mut pending: Vec<&str> = vec![];
    for line in keep[header_len..].iter() {
        if line.starts_with("# Not investigated") {
            // the heading of the entries that have no reason: it is written again below
        } else if line.starts_with('#') {
            pending.push(line);
        } else if line.trim().is_empty() {
            pending.clear();
        } else if failing.contains(line.trim()) && !pending.is_empty() {
            for comment in pending.drain(..) {
                reasons.push_str(comment);
                reasons.push('\n');
            }
            reasons.push_str(line);
            reasons.push_str("\n\n");
        } else {
            pending.clear();
        }
    }
    let described: BTreeSet<&str> = reasons.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    out.push_str(&reasons);
    if failing.iter().any(|name| !described.contains(name.as_str())) {
        out.push_str("# Not investigated yet (`WPT_UPDATE_EXPECTATIONS=1` writes this list from what the tests do)\n");
    }
    for name in failing {
        if !described.contains(name.as_str()) {
            out.push_str(name);
            out.push('\n');
        }
    }
    std::fs::write(path, out).unwrap();
}

/// Runs `f` for every item on all the cores, and returns the results in the order of the items.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| Default::default()).collect();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(index) else { break };
                *results[index].lock().unwrap() = Some(f(item));
            });
        }
    });
    results.into_iter().map(|r| r.into_inner().unwrap().unwrap()).collect()
}

/// Runs the command and kills it if it takes longer than `seconds`.
pub fn output_within(mut cmd: std::process::Command, seconds: u64) -> Option<std::process::Output> {
    use std::process::Stdio;
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let (mut stdout, mut stderr) = (child.stdout.take()?, child.stderr.take()?);
    let out_thread = std::thread::spawn(move || {
        let mut buffer = vec![];
        std::io::Read::read_to_end(&mut stdout, &mut buffer).ok();
        buffer
    });
    let err_thread = std::thread::spawn(move || {
        let mut buffer = vec![];
        std::io::Read::read_to_end(&mut stderr, &mut buffer).ok();
        buffer
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    // poll quickly at first: most of the commands of the tests finish within milliseconds
    let mut pause = std::time::Duration::from_micros(200);
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if std::time::Instant::now() > deadline {
            child.kill().ok();
            child.wait().ok();
            return None;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_millis(5));
    };
    Some(std::process::Output {
        status,
        stdout: out_thread.join().ok()?,
        stderr: err_thread.join().ok()?,
    })
}

pub fn collect_tests(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_tests(&path, out);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("html" | "htm" | "xht" | "xhtml")
        ) {
            out.push(path);
        }
    }
}

/// The test's path relative to `tests/wpt`, with `/` as separator.
pub fn test_name(test: &Path) -> String {
    test.strip_prefix(wpt_root())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// Paths listed in an expectations file (blank lines and `#` comments are ignored).
pub fn read_expectations(file: &str) -> BTreeSet<String> {
    std::fs::read_to_string(expectations_path(file))
        .unwrap()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Describes every expectation that refers to a file that does not exist.
pub fn stale_expectations(known_failures: &BTreeSet<String>) -> Vec<String> {
    known_failures
        .iter()
        .filter(|name| !wpt_root().join(name).exists())
        .map(|name| format!("expectations list missing test {}", name))
        .collect()
}

/// Where the PDF for `input` is written so it can be inspected by hand: one file per input under
/// `target/tmp/wpt-pdfs`, e.g. `css__CSS2__normal-flow__height-001.xht.pdf`.
pub fn pdf_path(input: &Path) -> PathBuf {
    pdf_dir().join(format!("{}.pdf", test_name(input).replace('/', "__")))
}

/// Where the `Do` operators (which paint an XObject) are in the text of a PDF: not the letters
/// " Do" in other places, like the "Public Domain" of an uncompressed ICC profile.
pub fn do_operators(pdf: &str) -> Vec<usize> {
    pdf.match_indices(" Do")
        .map(|(at, _)| at)
        .filter(|at| !pdf[at + 3..].starts_with(|c: char| c.is_alphanumeric()))
        .collect()
}

/// Appends the decompressed contents of all object streams to the PDF bytes, so that tests
/// can search for dictionaries (pages, annotations, ...) with plain text matching.
pub fn expand_object_streams(pdf: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut result = pdf.to_vec();
    let marker = b"/Type /ObjStm";
    let mut pos = 0;
    while let Some(found) = pdf[pos..].windows(marker.len()).position(|w| w == marker) {
        let at = pos + found;
        pos = at + marker.len();
        let Some(stream_start) = pdf[at..].windows(8).position(|w| w == b"\nstream\n") else {
            continue;
        };
        // an object stream that is not compressed (`--no-compression`) is in the text already
        if !pdf[at..at + stream_start].windows(12).any(|w| w == b"/FlateDecode") {
            continue;
        }
        let start = at + stream_start + 8;
        let Some(end) = pdf[start..].windows(10).position(|w| w == b"\nendstream") else {
            continue;
        };
        let mut inflated = Vec::new();
        flate2::read::ZlibDecoder::new(&pdf[start..start + end])
            .read_to_end(&mut inflated)
            .expect("object stream is not valid zlib data");
        result.push(b'\n');
        result.extend_from_slice(&inflated);
    }
    result
}

/// 2024-03-05T14:30:07Z.
pub const SOURCE_DATE_EPOCH: &str = "1709649007";

/// The `umbruch` binary, set up to use only its built-in fonts (`UMBRUCH_NO_SYSTEM_FONTS`), so
/// that the tests do not depend on the fonts installed on the machine, and with a fixed date for the files
/// (`SOURCE_DATE_EPOCH`), so that they do not depend on the time either.
pub fn umbruch() -> Result<std::process::Command, assert_cmd::cargo::CargoError> {
    use assert_cmd::prelude::*;
    let mut cmd = std::process::Command::cargo_bin(env!("CARGO_PKG_NAME"))?;
    cmd.env("UMBRUCH_NO_SYSTEM_FONTS", "1").env("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH);
    Ok(cmd)
}

/// The CSS of a document: the content of its `<style>` elements and its `style` attributes.
fn css_of(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut css = String::new();
    let mut rest = 0;
    while let Some(start) = lower[rest..].find("<style") {
        let start = rest + start;
        let Some(open_end) = lower[start..].find('>') else { break };
        let body = start + open_end + 1;
        let end = lower[body..].find("</style").map_or(lower.len(), |at| body + at);
        css.push_str(&lower[body..end]);
        css.push('\n');
        rest = end;
    }
    let mut rest = 0;
    while let Some(start) = lower[rest..].find("style=\"") {
        let body = rest + start + "style=\"".len();
        let end = lower[body..].find('"').map_or(lower.len(), |at| body + at);
        css.push_str(&lower[body..end]);
        css.push(';');
        rest = end;
    }
    css.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The texts of `unsupported.txt`: CSS that umbruch does not implement on purpose.
fn unsupported_features() -> &'static [String] {
    static FEATURES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FEATURES.get_or_init(|| {
        std::fs::read_to_string(expectations_path("unsupported.txt"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| line.to_ascii_lowercase().chars().filter(|c| !c.is_whitespace()).collect())
            .collect()
    })
}

/// The feature of `unsupported.txt` that the CSS of one of the documents uses, if any: such a
/// test is not run.
pub fn unsupported_feature(documents: &[&Path]) -> Option<&'static str> {
    let css: Vec<String> = documents
        .iter()
        .map(|path| css_of(&std::fs::read_to_string(path).unwrap_or_default()))
        .collect();
    unsupported_features()
        .iter()
        .find(|feature| css.iter().any(|css| css.contains(feature.as_str())))
        .map(String::as_str)
}

/// The directory for the files that a module of the tests writes (its inputs, dumps and outputs).
/// Every module has one of its own, because the modules run at the same time in one process and
/// would otherwise overwrite each other's `none.html`. `module` is `module_path!()`.
pub fn tmp_dir(module: &str) -> &'static Path {
    static DIRS: std::sync::Mutex<std::collections::BTreeMap<String, &'static Path>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());
    // `it::multicol` and `it::multicol::inner` are both `multicol`; in a test binary of its own
    // (`wpt`), the name of the binary is the first part
    let mut parts = module.split("::");
    let first = parts.next().unwrap_or("common");
    let name = if first == "it" { parts.next().unwrap_or(first) } else { first };
    let mut dirs = DIRS.lock().unwrap();
    dirs.entry(name.to_string()).or_insert_with(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        Box::leak(dir.into_boxed_path())
    })
}

/// The directory with a PDF of every document that the tests render, for inspecting them by hand
/// (`target/tmp/wpt-pdfs`): the names start with the module of the test, so they do not clash.
pub fn pdf_dir() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wpt-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
