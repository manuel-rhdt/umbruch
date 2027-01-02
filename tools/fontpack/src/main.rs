//! Builds the fonts that are embedded into Umbruch.
//!
//! The sources are listed in `resources/fonts/fonts.toml` with their URLs and SHA-256 sums; they
//! are downloaded (with `curl`) into a cache and checked against the sums. The full Noto fonts
//! are far too large to ship (the CJK fonts alone are tens of megabytes), so every font is
//! subset with skera (a port of harfbuzz's subsetter): the CJK fonts to the characters of the
//! legacy national standards (GB 2312, Big5 level 1, JIS X 0208, KS X 1001; see
//! `resources/fonts/cjk-charset.txt`) plus kana and punctuation, almost all other fonts only lose
//! their hinting, and a font whose license reserves its name stays as it is. Every subset is written as WOFF2 to `resources/fonts/bundled`, together with
//! `bundled_fonts.rs`, which lists the fonts and the metadata that `fontdb` reads from them
//! (families, weight, style), so that registering the fonts at start-up does not have to decode
//! any of them. `src/layout/text/font.rs` includes that file and decodes a font when it is first
//! used.
//!
//! Every written font is decoded again and compared with the subset it came from.

use read_fonts::collections::IntSet;
use read_fonts::types::{GlyphId, NameId, Tag};
use read_fonts::{FontRef, TableProvider};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use skera::{Plan, SubsetFlags, subset_font};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};
use ttf2woff2::{EncodeOptions, encode_with_options};

#[derive(Deserialize)]
struct Manifest {
    font: Vec<Spec>,
}

#[derive(Deserialize)]
struct Spec {
    /// Where to download the source from; the first URL that works.
    urls: Vec<String>,
    /// The SHA-256 of the downloaded file, in hex.
    sha256: String,
    /// The file in the downloaded archive (a zip) that is the font; none if the download is the font.
    member: Option<String>,
    /// The name of the written file (without the extension); the file stem of the font by default.
    name: Option<String>,
    /// `all` (the default), `cjk` or `unmodified`: what to keep of the font.
    #[serde(default)]
    keep: Keep,
    /// The index of the face in a font collection.
    #[serde(default)]
    face: u32,
    /// Whether the font is always built in, and not only with the `embedded-fonts` feature.
    #[serde(default = "yes")]
    core: bool,
    /// The name of the constant with the index of this font in `BUNDLED_FONTS`, if any.
    constant: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Keep {
    /// Everything, only the hinting is removed.
    #[default]
    All,
    /// The characters for the CJK fonts: the legacy standards' charset and common blocks.
    Cjk,
    /// The font as it is, hinting included. This is for fonts under the SIL Open Font License with
    /// a reserved font name, which a modified font must not have. (WOFF2 compression alone is not a
    /// modification.)
    Unmodified,
}

/// Blocks that are kept in the CJK fonts in addition to the characters of the charset file.
const CJK_BLOCKS: &[(u32, u32)] = &[
    (0x20, 0x7E),     // ASCII
    (0xA0, 0x17F),    // Latin-1 and Latin Extended-A
    (0x2000, 0x206F), // general punctuation
    (0x2190, 0x21FF), // arrows
    (0x2460, 0x24FF), // enclosed alphanumerics
    (0x25A0, 0x25FF), // geometric shapes
    (0x2E80, 0x2FDF), // radicals
    (0x3000, 0x30FF), // CJK punctuation, hiragana, katakana
    (0x3100, 0x312F), // bopomofo
    (0x3130, 0x318F), // hangul compatibility jamo
    (0x31F0, 0x31FF), // katakana extension
    (0x3200, 0x33FF), // enclosed CJK, compatibility
    (0x1100, 0x11FF), // hangul jamo
    (0xFE30, 0xFE4F), // CJK compatibility forms
    (0xFF00, 0xFFEF), // halfwidth and fullwidth forms
];

/// The layout features that the CJK fonts keep: the ones that harfbuzz's subsetter keeps by
/// default, as far as the fonts have them. The glyph closure of a feature adds glyphs, so
/// keeping all features makes the fonts bigger and numbers their glyphs differently.
const CJK_FEATURES: &[&[u8; 4]] = &[
    b"calt", b"ccmp", b"halt", b"kern", b"liga", b"ljmo", b"locl", b"mark", b"palt", b"tjmo", b"vert", b"vhal",
    b"vjmo", b"vkrn", b"vpal", b"vrt2",
];

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let fonts = root.join("resources/fonts");
    let mut cache = Path::new(env!("CARGO_MANIFEST_DIR")).join("cache");
    let mut check = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cache" => cache = PathBuf::from(args.next().expect("--cache needs a directory")),
            // Only verify that the written fonts are the ones that the manifest builds (their
            // sources are downloaded), without writing anything.
            "--check" => check = true,
            _ => panic!("usage: fontpack [--cache DIR] [--check]"),
        }
    }
    fs::create_dir_all(&cache).unwrap();

    let manifest: Manifest = toml::from_str(&fs::read_to_string(fonts.join("fonts.toml")).unwrap()).unwrap();
    let charset: Vec<char> =
        fs::read_to_string(fonts.join("cjk-charset.txt")).unwrap().chars().filter(|c| !c.is_whitespace()).collect();
    let out = fonts.join("bundled");
    if !check {
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).unwrap();
    }

    let mut entries: Vec<(String, String, bool, Option<String>)> = Vec::new(); // file, info, core, constant
    let mut stale = 0;
    for spec in &manifest.font {
        let file = fetch(spec, &cache);
        let data = match &spec.member {
            Some(member) => unzip(&file, member),
            None => fs::read(&file).unwrap(),
        };
        let stem = spec.name.clone().unwrap_or_else(|| {
            let path = spec.member.clone().unwrap_or_else(|| spec.urls[0].clone());
            Path::new(&path).file_stem().unwrap().to_str().unwrap().to_owned()
        });
        let name = format!("{stem}-{}.woff2", spec.face);
        let subset = subset(&data, spec, &charset).unwrap_or_else(|| panic!("{stem}: cannot subset"));
        let info = face_info(&subset).unwrap_or_else(|| panic!("{stem}: cannot read the subset"));
        let options = EncodeOptions { transform_glyf_loca: true, ..EncodeOptions::default() };
        let woff2 = encode_with_options(&subset, options).unwrap_or_else(|e| panic!("{stem}: {e}"));
        verify(&stem, &subset, &woff2);
        println!("{name}: {} -> {} bytes", subset.len(), woff2.len());
        if check {
            if fs::read(out.join(&name)).ok().as_deref() != Some(&woff2[..]) {
                eprintln!("{name} is not what the manifest builds");
                stale += 1;
            }
        } else {
            fs::write(out.join(&name), &woff2).unwrap();
        }
        entries.push((name, info, spec.core, spec.constant.clone()));
    }
    if check {
        assert!(stale == 0, "{stale} fonts are out of date; run fontpack without --check");
        return;
    }
    fs::write(out.join("bundled_fonts.rs"), listing(&entries)).unwrap();
}

/// The Rust source of the list of the embedded fonts.
///
/// The fonts that are not core are only built in with the `embedded-fonts` feature, so the
/// indices of the fonts after them depend on it.
fn listing(entries: &[(String, String, bool, Option<String>)]) -> String {
    let mut list = String::from("// Generated by tools/fontpack from resources/fonts/fonts.toml; do not edit.\n\n");
    list.push_str("pub(crate) static BUNDLED_FONTS: [EmbeddedFont; FONTS] = [\n");
    for (file, info, core, _) in entries {
        if !core {
            list.push_str("    #[cfg(feature = \"embedded-fonts\")]\n");
        }
        writeln!(
            list,
            "    EmbeddedFont::new(include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/resources/fonts/bundled/{file}\")), {info}),"
        )
        .unwrap();
    }
    list.push_str("];\n");
    for features in [true, false] {
        let cfg = if features { "feature = \"embedded-fonts\"" } else { "not(feature = \"embedded-fonts\")" };
        let selected: Vec<_> = entries.iter().filter(|(_, _, core, _)| features || *core).collect();
        writeln!(list, "#[cfg({cfg})]\nconst FONTS: usize = {};", selected.len()).unwrap();
        for (i, (_, _, _, constant)) in selected.iter().enumerate() {
            if let Some(name) = constant {
                writeln!(list, "#[cfg({cfg})]\npub(crate) const {name}: usize = {i};").unwrap();
            }
        }
    }
    list
}

/// The downloaded source of a font, from the cache or downloaded and checked against its sum.
fn fetch(spec: &Spec, cache: &Path) -> PathBuf {
    let path = cache.join(&spec.sha256);
    if path.exists() && sha256(&fs::read(&path).unwrap()) == spec.sha256 {
        return path;
    }
    for url in &spec.urls {
        let partial = path.with_extension("partial");
        let status = Command::new("curl").args(["--fail", "--silent", "--show-error", "--location", "-o"]).arg(&partial).arg(url).status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("cannot download {url}");
            continue;
        }
        let sum = sha256(&fs::read(&partial).unwrap());
        if sum != spec.sha256 {
            eprintln!("{url} has the sum {sum}, not {}", spec.sha256);
            let _ = fs::remove_file(&partial);
            continue;
        }
        fs::rename(&partial, &path).unwrap();
        return path;
    }
    panic!("no source of {} could be downloaded", spec.urls[0]);
}

fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unzip(file: &Path, member: &str) -> Vec<u8> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    let mut entry = archive.by_name(member).unwrap_or_else(|e| panic!("{member}: {e}"));
    let mut data = Vec::new();
    entry.read_to_end(&mut data).unwrap();
    data
}

/// The metadata of a font as `fontdb` reads it, as the source of an `EmbeddedFaceInfo`.
fn face_info(data: &[u8]) -> Option<String> {
    let mut db = fontdb::Database::new();
    db.load_font_data(data.to_vec());
    let mut faces = db.faces();
    let face = faces.next()?;
    if faces.next().is_some() {
        return None;
    }
    let families: Vec<String> =
        face.families.iter().map(|(name, language)| format!("({name:?}, fontdb::Language::{language:?})")).collect();
    Some(format!(
        "EmbeddedFaceInfo {{ families: &[{}], post_script_name: {:?}, style: fontdb::Style::{:?}, weight: {}, stretch: fontdb::Stretch::{:?}, monospaced: {} }}",
        families.join(", "),
        face.post_script_name,
        face.style,
        face.weight.0,
        face.stretch,
        face.monospaced,
    ))
}

fn subset(data: &[u8], spec: &Spec, charset: &[char]) -> Option<Vec<u8>> {
    let font = FontRef::from_index(data, spec.face).ok()?;
    // skera does not instantiate variable fonts: their variation tables would be kept, and the
    // font would be bigger and still variable. The bundled fonts are static; a variable one
    // has to be pinned to its default instance first.
    assert!(
        font.table_data(Tag::new(b"fvar")).is_none(),
        "{} is a variable font; it has to be instantiated before it is bundled",
        spec.urls[0]
    );
    if spec.keep == Keep::Unmodified {
        return Some(data.to_vec());
    }
    let mut gids = IntSet::<GlyphId>::empty();
    let mut unicodes = IntSet::<u32>::empty();
    let mut features = IntSet::<Tag>::all();
    let mut names = IntSet::<NameId>::empty();
    let mut languages = IntSet::<u16>::empty();
    // Hinting is removed, and the layout features are kept: they shape the scripts and select the
    // regional glyph variants.
    let mut flags = SubsetFlags::SUBSET_FLAGS_NO_HINTING | SubsetFlags::SUBSET_FLAGS_NOTDEF_OUTLINE;
    match spec.keep {
        Keep::Unmodified => unreachable!("handled above"),
        Keep::All => {
            gids = IntSet::all();
            unicodes = IntSet::all();
            names = IntSet::all();
            languages = IntSet::all();
            flags |= SubsetFlags::SUBSET_FLAGS_PASSTHROUGH_UNRECOGNIZED;
        }
        Keep::Cjk => {
            for &(first, last) in CJK_BLOCKS {
                unicodes.insert_range(first..=last);
            }
            for &c in charset {
                unicodes.insert(c as u32);
            }
            features = CJK_FEATURES.iter().map(|tag| Tag::new(tag)).collect();
            // the copyright, family, subfamily, unique, full and PostScript names, in English
            for id in 0..=6 {
                names.insert(NameId::new(id));
            }
            languages.insert(0x0409);
        }
    }
    let plan = Plan::new(&gids, &unicodes, &font, flags, &IntSet::empty(), &IntSet::all(), &features, &names, &languages);
    subset_font(&font, &plan).ok()
}

/// Panics unless `woff2` decodes to the font `subset`: the same tables, and the same glyph
/// outlines (the glyf transform of WOFF2 keeps the outlines, not the bytes of the glyphs).
fn verify(name: &str, subset: &[u8], woff2: &[u8]) {
    let decoded = wuff::decompress_woff2(woff2).unwrap_or_else(|e| panic!("{name}: the WOFF2 file is not valid: {e}"));
    let (a, b) = (FontRef::new(subset).unwrap(), FontRef::new(&decoded).unwrap());
    let tags = |font: &FontRef| -> Vec<Tag> { font.table_directory.table_records().iter().map(|r| r.tag()).collect() };
    let mut expected = tags(&a);
    let mut actual = tags(&b);
    expected.sort();
    actual.sort();
    assert_eq!(expected, actual, "{name}: the decoded font has other tables");
    for tag in expected {
        let (x, y) = (a.table_data(tag).unwrap(), b.table_data(tag).unwrap());
        match &tag.to_be_bytes() {
            // checked glyph by glyph below; the head table differs in checkSumAdjustment and the loca format
            b"glyf" | b"loca" | b"head" => {}
            _ => assert!(trimmed(x.as_bytes()) == trimmed(y.as_bytes()), "{name}: the table {tag} differs"),
        }
    }
    if let (Ok(ha), Ok(hb)) = (a.head(), b.head()) {
        assert_eq!(ha.units_per_em(), hb.units_per_em(), "{name}: units per em differ");
    }
    if a.table_data(Tag::new(b"glyf")).is_some() {
        assert!(outlines(subset) == outlines(&decoded), "{name}: the glyphs differ");
    }
}

/// The outline of every glyph, as the commands that draw it.
fn outlines(data: &[u8]) -> Vec<Vec<(u8, [f32; 6])>> {
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::{DrawSettings, OutlinePen};

    #[derive(Default)]
    struct Recorder(Vec<(u8, [f32; 6])>);
    impl OutlinePen for Recorder {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push((0, [x, y, 0.0, 0.0, 0.0, 0.0]));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push((1, [x, y, 0.0, 0.0, 0.0, 0.0]));
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.0.push((2, [cx, cy, x, y, 0.0, 0.0]));
        }
        fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
            self.0.push((3, [cx0, cy0, cx1, cy1, x, y]));
        }
        fn close(&mut self) {
            self.0.push((4, [0.0; 6]));
        }
    }

    let font = skrifa::FontRef::new(data).unwrap();
    font.outline_glyphs()
        .iter()
        .map(|(_, glyph)| {
            let mut pen = Recorder::default();
            let _ = glyph.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen);
            pen.0
        })
        .collect()
}

/// The data without the zero padding at its end.
fn trimmed(data: &[u8]) -> &[u8] {
    let end = data.iter().rposition(|&byte| byte != 0).map_or(0, |i| i + 1);
    &data[..end]
}
