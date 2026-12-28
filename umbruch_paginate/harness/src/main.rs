//! `paginate_harness`: one fixture in, one metrics JSON out.
//!
//! The binary links `umbruch_paginate` and nothing else, so a candidate search can be evaluated
//! without building the engine (Kernel, fonts, Taffy, ECS). It runs the crate's own pipeline
//! unchanged: the fixture becomes a [`GalleyFlow`] (a flow plus the [`LayoutService`] that answers
//! for it), a [`Problem`], a [`Kernel`], a [`PageGraph`], and the cheapest path through it
//! ([`ExactSolver`]).
//!
//! **The objective is pinned.** Every cost and every metric here comes from the crate's own
//! [`CssObjective`] / [`CssCost`] at the crate's own constants. There is no field, flag or
//! environment variable that changes it: a fixture may *state* the values it was authored
//! against, and the harness refuses any value that is not the crate's. What is to be compared is
//! the search, not the yardstick, and the yardstick is not a knob of this tool.
//!
//! ```text
//! paginate_harness <fixture.json> [out.json] [--pages <positions.json>] [--emit-pages <file>]
//!                  [--no-runtime] [--per-page] [--repeat N]
//! ```
//!
//! `<fixture.json>` may be `-` for stdin. Without `out.json` the metrics go to stdout. The metrics
//! are written only if the run succeeded: a fixture that does not parse, an unknown field, or a
//! page sequence the kernel rejects is an error on stderr and exit code 2. A run whose *gates*
//! fail still writes its metrics and exits 0 — the gates are values in the JSON.
//!
//! # Fixture schema (version 1)
//!
//! The schema is declarative: every size a box or a line of a paragraph has is written down, so a
//! fixture produces the same pages on every machine. Nothing here measures text, reads a font or
//! touches the network.
//!
//! ```json
//! {
//!   "schema": 1,
//!   "name": "prose-a4-01",
//!   "description": "one line on what this document is",
//!   "stress": ["prose-headings", "widow-pressure"],
//!   "page": {
//!     "size": "A4",
//!     "width": 595.276,
//!     "height": 841.89,
//!     "margins": { "top": 56.7, "right": 56.7, "bottom": 56.7, "left": 56.7 },
//!     "rtl": false,
//!     "footnote_area": { "overhead": 6.0, "max_content_height": 96.0 }
//!   },
//!   "max_pages": 12,
//!   "objective": { "kind": "css" },
//!   "flow": [ ...items... ]
//! }
//! ```
//!
//! * `schema` — must be `1`. A fixture from another version is refused, never guessed at.
//! * `name` — copied into the metrics; must not be empty.
//! * `description`, `stress` — documentation; `stress` names the failure modes the fixture aims
//!   at. Neither is measured.
//! * `page.size` — a human label only (`"A4"`, `"US Letter"`, `"Custom 480x680"`); never used.
//! * `page.width`, `page.height` — the page box, in `page.unit`.
//! * `page.unit` — `"pt"` (default, the unit of the fixture corpus; 1 pt = 4/3 px, the engine's
//!   convention), `"px"`, or `"mm"`. It applies to **every** length in the fixture: page,
//!   margins, flow extents, footnote area. The content box is `width - left - right` by
//!   `height - top - bottom` and must not be empty.
//! * `page.margins` — non-negative, and must leave a content box.
//! * `page.rtl` — the pages are bound on the right, so the first page is a left page (it decides
//!   the kind of a page, which the `hyphenate-limit-last: spread` rule asks for).
//! * `page.footnote_area` — the space for notes. Omit it and no note is ever placed: a fixture
//!   with `notes` or `side: "footnote"` floats needs it. `overhead` is the margin, border and
//!   padding of the area, charged once on a page that has notes; `max_content_height` caps the
//!   area on a page that also has body text. The area is as wide as the page's content box.
//! * `max_pages` — an upper bound on the number of pages; omit for no bound.
//! * `objective` — `{ "kind": "css" }` and nothing else, in practice. `kind` must be `"css"`. A
//!   fixture may also state `line_tolerance` and `slack_exponent`, but only at the crate's pinned
//!   values (`2000.0` and `3.0`), and `rtl` (which is page binding, not tuning). Anything else is
//!   refused with a message that says the objective is not a knob of this harness.
//! * `flow` — the items of the document, in order.
//!
//! Unknown fields are refused everywhere (`deny_unknown_fields`), because a typo in a fixture
//! (`"heigth"`, `"orpans"`) would otherwise change what is measured without a word.
//!
//! ## Flow items
//!
//! Every item is an object with a `kind`. Lengths are in `page.unit`.
//!
//! ```json
//! { "kind": "box", "extent": 240.0, "role": "figure", "text": "Figure 1: ...", "level": 2 }
//! ```
//! A box that cannot be split (a heading line, a figure, a table row, a rule, a display block).
//! `role`, `text` and `level` are documentation. A box taller than the page content box is legal
//! input: it gets a page of its own and is counted in `overflow_pages_allowed`.
//!
//! ```json
//! { "kind": "gap", "extent": 9.0 }
//! ```
//! A collapsed margin. Discarded at the start and the end of a page; kept after a forced break
//! and at the start of the document.
//!
//! ```json
//! { "kind": "break", "break": "allowed", "level": "page" }
//! ```
//! A place where a page may end. `break` is `"allowed"` (default), `"avoid"`, `"unwanted"` (no property is
//! against it, but it counts like a break that `orphans` are against), `"forced"`, `"forced-left"` or `"forced-right"`; `level` is `"page"` (default) or `"column"`. A break is
//! the only way to end a page between two boxes: two adjacent boxes without one are glued.
//!
//! ```json
//! { "kind": "paragraph", "lines": [12.0, { "extent": 12.0, "hyphen": "page" }],
//!   "orphans": 2, "widows": 2, "break_inside": "auto", "lang": "en", "indent": 0.0,
//!   "text": "optional note, never measured",
//!   "notes": [ { "extent": 36.0, "policy": "line", "after_line": 8, "text": "1. Note." } ] }
//! ```
//! A paragraph whose lines are rigid. `lines` is one entry per line, in order: the number is the
//! line's extent, an object may add `hyphen` (`"none"`, `"spread"`, `"page"`, `"column"`), which
//! says the line ends in a hyphen and where such a line should not be the last of a page
//! (`hyphenate-limit-last`); a page that ends after one costs the room
//! `CssObjective::HYPHEN_END_LINES` for it. `orphans` and `widows` default to 2. `break_inside` is
//! `"auto"` or `"avoid"` (every break between the lines becomes an `avoid` break,
//! `break-inside: avoid`). `lang`, `indent` and `text` are documentation.
//!
//! `notes` are footnote calls in this paragraph, each answered through
//! [`LayoutService::footnote_calls`] when a page holds the line that calls it: `after_line` is the
//! 0-based index of that line (omit it for the last line), `policy` is `"auto"`, `"line"` or
//! `"block"` ([`FootnotePolicy`]) and `extent` is the height of the whole note in the note area.
//! A note that does not fit waits, and the wait is counted in `footnote_start_delay`.
//!
//! ```json
//! { "kind": "float", "extent": 120.0, "side": "top", "text": "Figure 2" }
//! ```
//! A float, in the manner of TeX: it is called for here and takes room at the `"top"` or the
//! `"bottom"` of that page (or a later one), or, with `side: "footnote"`, in the note area at the
//! bottom. The box is not part of the flow.
//!
//! ```json
//! { "kind": "container", "columns": 2, "fill": "balance",
//!   "edges": { "top": 0.0, "bottom": 0.0 }, "break_inside": "auto",
//!   "flow": [ ...items... ] }
//! ```
//! A multi-column container that is split over pages. Its `flow` is a flow of its own and may hold
//! boxes, gaps, breaks, paragraphs and further containers, but no floats. `fill` is `"balance"` (default), `"balance-all"` or `"auto"`; `edges` are the padding
//! and the border at the top of the first and at the bottom of the last fragment.
//!
//! What the schema cannot express, and why — so nobody measures a knob that is dead:
//!
//! * **Line demerits and alternative breakings.** `Problem::variants.extra` stays 0 and the
//!   service reports one breaking per paragraph, so `PageFill::line_demerits` is always 0 and
//!   `CssObjective::line_room` never charges anything.
//! * **Footnote calls inside a container.** A container's fragments are planned by the crate's own
//!   [`GalleyService`], which has no calls; calls are supported in the top-level flow only.
//!
//! # Scoring a given page sequence, not searching
//!
//! `--pages <positions.json>` does not search: it takes the pages a search returned, checks them
//! against the kernel, and reports the same metrics and gates for them. The file lists where each
//! page *starts*, in the flow's terms, and runs to the end of the document:
//!
//! ```json
//! { "pages": [ { "item": 0 }, { "item": 7 }, { "item": 12, "cut": 3 }, { "item": 20 } ] }
//! ```
//!
//! `{ "item": n }` is in front of the flow's item `n`; `{ "item": n, "cut": k }` is inside the
//! paragraph that is item `n`, in front of the part of it that starts at cut `k`; a page that
//! starts inside a container writes `{ "item": n, "container": { "at": i } }`, where `i` is the
//! item of the container's own flow that the fragment starts in front of (plus `"cut": c` when it
//! starts inside one of them, and `"waiting": w` for the floats that wait for a column). The items of
//! a container in it are counted behind that container and in front of the item that follows it.
//!
//! The sequence is realized through [`Kernel::realize`], the crate's own check, so a sequence the
//! kernel does not allow (a page that does not end where the next one starts, a page number that
//! does not follow) is an error, not a low score. The cost in the metrics is then recomputed
//! here, page by page, with the pinned objective — never taken from the search that produced the
//! sequence. `source` in the metrics says which of the two modes ran.
//!
//! `--emit-pages <file>` writes the sequence the run produced, in the form `--pages` reads, so a
//! search outside this binary can hand its answer back and have its cost recomputed in a fresh
//! process.
//!
//! # Metrics
//!
//! The L1 set. Keys are in a fixed order (the field order of the serializers), floats are rounded
//! to six decimals, and no map is ever serialized, so two runs of the same fixture produce
//! byte-identical output — except for `runtime_us`, which is wall clock. Pass `--no-runtime` to
//! drop that object and compare two runs byte for byte.
//!
//! * `gates` — the hard gates; `ok` is `false` if any of them is violated, and the offending page
//!   or item numbers are listed:
//!   - `conservation` — the pages chain end to end (each page ends where the next one starts, the
//!     first starts at the document start, the last ends at the document end) and every content
//!     item (box, paragraph, container, float) is placed on exactly one page. A `gap` may be
//!     discarded at the edge of a page — that is not a loss — and a `break` is structure.
//!   - `overflow` — no page is taller than its content box unless the page holds a single
//!     unbreakable item that is taller than the box (which CSS allows and the crate flags as
//!     `PageFill::overflow`); those pages are counted in `allowed`, not held against the run.
//!   - `avoid_inside` — no page ends inside a `break-inside: avoid` paragraph that would have
//!     fitted on one page. A break inside one that does not fit is legal (there is no other way)
//!     and is counted in `splits` only.
//!   - `footnotes` — no unsatisfied line or block footnote constraint.
//! * `metrics` — `page_count`, `empty_pages` (pages a left/right break made and that carry
//!   nothing), `orphans`, `widows`, `avoided_breaks` (pages ending at an `avoid` break),
//!   `hyphen_end_pages` (pages that end after a hyphenated line whose limit applies),
//!   `overflow_pages` (and how many of them are `allowed`), the three footnote counters, the
//!   `cost` the pinned objective gives these pages (field for field, so a candidate is compared
//!   to a baseline without a second implementation), `last_page_fill`, and three statistics
//!   blocks — `fill` (used / block size, over all pages), `fill_without_last` (the same without
//!   the last page, whose fill the objective does not charge for) and `slack` (room left on the
//!   pages whose room is charged: not the last one, not one that ends at a forced break), each
//!   with `mean`, `variance` (population), `stddev`, `min`, `max` and `count`.
//!   `fixture.notes` is how many footnote calls the fixture declares, so a run can tell a
//!   footnote-free fixture from a service that lost them.
//! * `runtime_us` — `parse` (reading the fixture and building the problem), `solve` (the whole
//!   pipeline, last run: `Kernel::new` .. `realize`), `solve_min` (the fastest of `repeats`
//!   runs), `total` (the whole process up to here) and `repeats`.
//!
//! With `--per-page` the metrics gain `page_stats`, one entry per page: `used`, `block`, `fill`,
//! `slack` (null when the page's room is not charged), `end_kind`, `hyphen_end`, `orphan`,
//! `widow`, `overflow`.
//!
//! # Determinism
//!
//! No randomness, no clock in any decision, no network, no environment variable is read (the
//! arguments are the only input), and no hash map is walked into the output. The solver's
//! tie-breaking is the crate's own (the earliest start of the last page wins), so the same
//! fixture and the same binary give the same pages and the same numbers.
//!
//! [`LayoutService`]: umbruch_paginate::LayoutService
//! [`Kernel::realize`]: umbruch_paginate::Kernel::realize

use std::io::Read;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use umbruch_paginate::{
    BoxRef, BreakKind, BreakLevel, ColumnFill, ContainerCut, ContainerFloat, CssCost, CssObjective, Cut, ExactSolver,
    FloatList, FloatSide, FootnoteArea, FootnoteCall, FootnotePolicy, Fragment, GalleyFlow, GalleyService, HyphenLimit,
    Item, Kernel, LayoutService, NodeRef, Objective, PageFill, PageSpec, PageStart, PageTable, ParId, ParLine, PlacedFloat,
    Position, Problem, Room, Scope, Solution, Solver, Workspace,
};

/// The version of the fixture schema this binary understands.
const SCHEMA: u32 = 1;

/// How far past the content box a page may be before it counts as an overflow (in px).
const EPS: f64 = 1e-3;

/// The exponent of the room that a page costs with (`CssCost::slack_of` cubes it). Named here so
/// that a fixture that states it can be checked against it.
const SLACK_EXPONENT: f64 = 3.0;

const USAGE: &str = "usage: paginate_harness <fixture.json> [out.json] [--pages <positions.json>]\n                      [--emit-pages <file>] [--no-runtime] [--per-page] [--repeat N]\n\n  <fixture.json>        a fixture, or `-` for stdin\n  [out.json]            where the metrics go (default: stdout)\n  --pages <file>        do not search: score the page sequence in <file> (`-` for stdin)\n  --emit-pages <file>   write the pages of this run as a sequence `--pages` reads\n  --no-runtime          leave `runtime_us` out, so two runs compare byte for byte\n  --per-page            add `page_stats`, one entry per page\n  --repeat N            run the pipeline N times and report the fastest (default 1)\n";

fn main() -> ExitCode {
    let started = Instant::now();
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("paginate_harness: {message}");
            return ExitCode::from(2);
        }
    };
    if args.help {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(&args, started) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("paginate_harness: {message}");
            ExitCode::from(2)
        }
    }
}

// ---------------------------------------------------------------- arguments

#[derive(Debug, Default)]
struct Args {
    fixture: Option<String>,
    out: Option<String>,
    pages: Option<String>,
    emit_pages: Option<String>,
    no_runtime: bool,
    per_page: bool,
    repeat: u32,
    help: bool,
}

impl Args {
    fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
        let mut parsed = Args { repeat: 1, ..Args::default() };
        let mut positionals: Vec<String> = vec![];
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--no-runtime" => parsed.no_runtime = true,
                "--per-page" => parsed.per_page = true,
                "--help" | "-h" => parsed.help = true,
                "--repeat" => {
                    let value = args.next().ok_or("--repeat needs a number")?;
                    parsed.repeat = value.parse().map_err(|_| format!("--repeat {value}: not a number"))?;
                    if parsed.repeat == 0 {
                        return Err("--repeat 0 would not run the pipeline".into());
                    }
                }
                "--pages" => parsed.pages = Some(args.next().ok_or("--pages needs a file")?),
                "--emit-pages" => parsed.emit_pages = Some(args.next().ok_or("--emit-pages needs a file")?),
                other if other.starts_with("--") => return Err(format!("unknown flag {other}")),
                other => positionals.push(other.to_string()),
            }
        }
        if parsed.help {
            return Ok(parsed);
        }
        let mut positionals = positionals.into_iter();
        parsed.fixture = Some(positionals.next().ok_or("no fixture given")?);
        parsed.out = positionals.next();
        if let Some(extra) = positionals.next() {
            return Err(format!("unexpected argument {extra}"));
        }
        if parsed.fixture.as_deref() == Some("-") && parsed.pages.as_deref() == Some("-") {
            return Err("the fixture and --pages cannot both come from stdin".into());
        }
        Ok(parsed)
    }
}

// ---------------------------------------------------------------- fixtures

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureJson {
    schema: u32,
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    description: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    stress: Vec<String>,
    page: PageJson,
    #[serde(default)]
    max_pages: Option<usize>,
    #[serde(default)]
    objective: ObjectiveJson,
    flow: Vec<FlowJson>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageJson {
    width: f32,
    height: f32,
    /// A human label (`"A4"`, `"US Letter"`); never used.
    #[serde(default)]
    #[allow(dead_code)]
    size: Option<String>,
    #[serde(default)]
    unit: Unit,
    #[serde(default)]
    margins: MarginsJson,
    #[serde(default)]
    rtl: bool,
    #[serde(default)]
    footnote_area: Option<FootnoteJson>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarginsJson {
    #[serde(default)]
    top: f32,
    #[serde(default)]
    right: f32,
    #[serde(default)]
    bottom: f32,
    #[serde(default)]
    left: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FootnoteJson {
    #[serde(default)]
    overhead: f32,
    #[serde(default)]
    max_content_height: Option<f32>,
}

/// The unit of every length in a fixture. `pt` is the default because that is the unit the fixture
/// corpus is authored in; 1 pt = 4/3 px is the engine's own convention.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Unit {
    Px,
    #[default]
    Pt,
    Mm,
}

impl Unit {
    /// How many px a length of this unit is.
    fn factor(self) -> f64 {
        match self {
            Unit::Px => 1.0,
            Unit::Pt => 4.0 / 3.0,
            Unit::Mm => 96.0 / 25.4,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Unit::Px => "px",
            Unit::Pt => "pt",
            Unit::Mm => "mm",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum FlowJson {
    Box {
        extent: f32,
        /// Descriptive: `heading`, `figure`, `table-row`, ... Never measured.
        #[serde(default)]
        #[allow(dead_code)]
        role: Option<String>,
        #[serde(default)]
        #[allow(dead_code)]
        text: Option<String>,
        #[serde(default)]
        #[allow(dead_code)]
        level: Option<u32>,
    },
    Gap {
        extent: f32,
    },
    Break {
        #[serde(rename = "break", default)]
        kind: BreakJson,
        #[serde(default)]
        level: LevelJson,
    },
    Float {
        extent: f32,
        #[serde(default)]
        side: SideJson,
        #[serde(default)]
        #[allow(dead_code)]
        text: Option<String>,
    },
    Paragraph {
        lines: Vec<LineJson>,
        #[serde(default = "default_two")]
        orphans: u32,
        #[serde(default = "default_two")]
        widows: u32,
        #[serde(default)]
        break_inside: InsideJson,
        #[serde(default)]
        #[allow(dead_code)]
        lang: Option<String>,
        #[serde(default)]
        #[allow(dead_code)]
        indent: Option<f32>,
        /// Documentation only: what the paragraph stands for. Never measured.
        #[serde(default)]
        #[allow(dead_code)]
        text: Option<String>,
        #[serde(default)]
        notes: Vec<NoteJson>,
    },
    Container {
        columns: u32,
        #[serde(rename = "fill", default)]
        column_fill: FillJson,
        #[serde(default)]
        edges: EdgesJson,
        #[serde(default)]
        break_inside: InsideJson,
        #[serde(rename = "flow")]
        flow: Vec<FlowJson>,
    },
}

fn default_two() -> u32 {
    2
}

/// One line of a paragraph: its extent, and whether it ends in a hyphen where that should not be
/// the last line of a page.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum LineJson {
    Extent(f32),
    Line {
        extent: f32,
        #[serde(default)]
        hyphen: HyphenJson,
    },
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum HyphenJson {
    #[default]
    None,
    Spread,
    Page,
    Column,
}

impl From<HyphenJson> for HyphenLimit {
    fn from(hyphen: HyphenJson) -> HyphenLimit {
        match hyphen {
            HyphenJson::None => HyphenLimit::None,
            HyphenJson::Spread => HyphenLimit::Spread,
            HyphenJson::Page => HyphenLimit::Page,
            HyphenJson::Column => HyphenLimit::Column,
        }
    }
}

/// A footnote call in a paragraph.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteJson {
    extent: f32,
    #[serde(default)]
    policy: PolicyJson,
    /// The 0-based index of the line that calls the note; the last line if omitted.
    #[serde(default)]
    after_line: Option<u32>,
    #[serde(default)]
    #[allow(dead_code)]
    text: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum PolicyJson {
    #[default]
    Auto,
    Line,
    Block,
}

impl From<PolicyJson> for FootnotePolicy {
    fn from(policy: PolicyJson) -> FootnotePolicy {
        match policy {
            PolicyJson::Auto => FootnotePolicy::Auto,
            PolicyJson::Line => FootnotePolicy::Line,
            PolicyJson::Block => FootnotePolicy::Block,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum BreakJson {
    #[default]
    Allowed,
    Avoid,
    Unwanted,
    Forced,
    ForcedLeft,
    ForcedRight,
}

impl From<BreakJson> for BreakKind {
    fn from(kind: BreakJson) -> BreakKind {
        match kind {
            BreakJson::Allowed => BreakKind::Allowed,
            BreakJson::Avoid => BreakKind::Avoid,
            BreakJson::Unwanted => BreakKind::Unwanted,
            BreakJson::Forced => BreakKind::Forced,
            BreakJson::ForcedLeft => BreakKind::ForcedLeft,
            BreakJson::ForcedRight => BreakKind::ForcedRight,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum LevelJson {
    #[default]
    Page,
    Column,
}

impl From<LevelJson> for BreakLevel {
    fn from(level: LevelJson) -> BreakLevel {
        match level {
            LevelJson::Page => BreakLevel::Page,
            LevelJson::Column => BreakLevel::Column,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SideJson {
    #[default]
    Top,
    Bottom,
    Footnote,
}

impl From<SideJson> for FloatSide {
    fn from(side: SideJson) -> FloatSide {
        match side {
            SideJson::Top => FloatSide::Top,
            SideJson::Bottom => FloatSide::Bottom,
            SideJson::Footnote => FloatSide::Footnote,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum InsideJson {
    #[default]
    Auto,
    Avoid,
}

impl InsideJson {
    fn avoid(self) -> bool {
        matches!(self, InsideJson::Avoid)
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum FillJson {
    #[default]
    Balance,
    BalanceAll,
    Auto,
}

impl From<FillJson> for ColumnFill {
    fn from(fill: FillJson) -> ColumnFill {
        match fill {
            FillJson::Balance => ColumnFill::Balance,
            FillJson::BalanceAll => ColumnFill::BalanceAll,
            FillJson::Auto => ColumnFill::Auto,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgesJson {
    #[serde(default)]
    top: f32,
    #[serde(default)]
    bottom: f32,
}

/// The fixture's `objective` block. It exists so a fixture says which yardstick it was authored
/// for; the values may be stated, and must be the crate's own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectiveJson {
    #[serde(default = "css_kind")]
    kind: String,
    #[serde(default)]
    line_tolerance: Option<f64>,
    #[serde(default)]
    slack_exponent: Option<f64>,
    #[serde(default)]
    rtl: Option<bool>,
}

impl Default for ObjectiveJson {
    fn default() -> Self {
        ObjectiveJson { kind: css_kind(), line_tolerance: None, slack_exponent: None, rtl: None }
    }
}

fn css_kind() -> String {
    "css".to_string()
}

/// A length of the fixture, in px.
fn px(value: f32, factor: f64) -> Result<f64, String> {
    let value = f64::from(value) * factor;
    if !value.is_finite() {
        return Err("a length is not a finite number".into());
    }
    if value < 0.0 {
        return Err(format!("a length is negative ({value} px)"));
    }
    Ok(value)
}

// ---------------------------------------------------------------- the page sequence to score

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageSequenceJson {
    pages: Vec<PagePositionJson>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PagePositionJson {
    item: usize,
    #[serde(default)]
    cut: Option<u32>,
    /// Where inside a container the page starts, if it starts in one.
    #[serde(default)]
    container: Option<ContainerPositionJson>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContainerPositionJson {
    /// The item of the container's own flow that the fragment starts in front of.
    at: u32,
    #[serde(default)]
    cut: Option<u32>,
    /// The first float of the content from which something waits for a column.
    #[serde(default)]
    waiting: Option<u32>,
}

impl PagePositionJson {
    fn position(&self) -> Position {
        if let Some(container) = &self.container {
            return Position::InContainer {
                item: self.item,
                cut: ContainerCut { item: container.at, cut: container.cut.map(Cut), waiting: container.waiting, lanes: None, notes: None },
            };
        }
        match self.cut {
            None => Position::Item(self.item),
            Some(cut) => Position::InParagraph { item: self.item, cut: Cut(cut) },
        }
    }
}

#[derive(Debug, Serialize)]
struct PageSequenceOut {
    pages: Vec<PagePositionOut>,
}

#[derive(Debug, Serialize)]
struct PagePositionOut {
    item: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    container: Option<ContainerPositionOut>,
}

#[derive(Debug, Serialize)]
struct ContainerPositionOut {
    /// The item of the container's own flow that the fragment starts in front of.
    at: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting: Option<u32>,
}

impl From<Position> for PagePositionOut {
    fn from(position: Position) -> PagePositionOut {
        match position {
            Position::Item(item) => PagePositionOut { item, cut: None, container: None },
            Position::InParagraph { item, cut } => PagePositionOut { item, cut: Some(cut.0), container: None },
            Position::InContainer { item, cut } => PagePositionOut {
                item,
                cut: None,
                container: Some(ContainerPositionOut { at: cut.item, cut: cut.cut.map(|cut| cut.0), waiting: cut.waiting }),
            },
        }
    }
}

// ---------------------------------------------------------------- the flow being measured

/// One line of a paragraph as the service reports it.
#[derive(Debug, Clone, Copy)]
struct LineSpec {
    extent: f64,
    hyphen: HyphenLimit,
}

/// A note as the fixture declared it, before the service had a box for it.
#[derive(Debug, Clone, Copy)]
struct NoteDraft {
    /// The 0-based index of the line that calls the note.
    call_line: usize,
    extent: f64,
    policy: FootnotePolicy,
}

/// A footnote call once the service has a box for the note.
#[derive(Debug, Clone, Copy)]
struct NoteSpec {
    call_line: usize,
    note: BoxRef,
    policy: FootnotePolicy,
}

/// A paragraph of the flow, as the service reports its lines and the audit reads its size.
#[derive(Debug, Clone, Default)]
struct ParSpec {
    lines: Vec<LineSpec>,
    notes: Vec<NoteSpec>,
    pending: Vec<NoteDraft>,
}

impl ParSpec {
    fn extent(&self) -> f64 {
        self.lines.iter().map(|line| line.extent).sum()
    }
}

/// What an item of the top-level flow is, for the audit. The kernel tells the pages apart by
/// position; this says which positions must be placed exactly once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Content,
    Gap,
    Break,
    Float,
}

/// A paragraph of the top-level flow, as far as the audit needs it.
#[derive(Debug, Clone, Copy)]
struct ParagraphIr {
    /// The paragraph's number, into [`Built::par_specs`].
    par_index: usize,
    avoid_inside: bool,
}

/// The flow of a fixture, with what the audit needs beside the [`GalleyFlow`] the crate works on.
struct Built {
    flow: GalleyFlow,
    classes: Vec<Class>,
    paragraphs: Vec<Option<ParagraphIr>>,
    /// The paragraphs, by `ParId`: the service answers `lines` and `footnote_calls` from here.
    par_specs: Vec<ParSpec>,
    /// The top-level items that are containers with `break-inside: avoid`: the galley service
    /// builds every container as breakable, so the flag is patched into the problem after.
    container_avoid: Vec<usize>,
    content_items: usize,
    notes: usize,
}

/// The flow of a fixture and the paragraph specs beside it, built together so that the paragraph
/// numbers of the service and the specs stay in step (a container takes the numbers of its own
/// paragraphs after the ones the flow has so far, exactly as [`GalleyFlow::container`] does).
struct FlowBuild {
    flow: GalleyFlow,
    par_specs: Vec<ParSpec>,
}

struct FlowParts {
    classes: Vec<Class>,
    paragraphs: Vec<Option<ParagraphIr>>,
    container_avoid: Vec<usize>,
    content_items: usize,
    notes: usize,
}

fn build_flow(items: &[FlowJson], factor: f64, top: bool) -> Result<(FlowBuild, FlowParts), String> {
    let mut build = FlowBuild { flow: GalleyFlow::new(), par_specs: vec![] };
    let mut parts = FlowParts { classes: vec![], paragraphs: vec![], container_avoid: vec![], content_items: 0, notes: 0 };

    for (index, item) in items.iter().enumerate() {
        match item {
            FlowJson::Box { extent, .. } => {
                build.flow.content(px(*extent, factor)?);
                if top {
                    parts.classes.push(Class::Content);
                    parts.paragraphs.push(None);
                    parts.content_items += 1;
                }
            }
            FlowJson::Gap { extent } => {
                build.flow.gap(px(*extent, factor)?);
                if top {
                    parts.classes.push(Class::Gap);
                    parts.paragraphs.push(None);
                }
            }
            FlowJson::Break { kind, level } => {
                build.flow.break_at((*kind).into(), (*level).into());
                if top {
                    parts.classes.push(Class::Break);
                    parts.paragraphs.push(None);
                }
            }
            FlowJson::Float { extent, side, .. } => {
                if !top {
                    return Err(format!("flow item {index}: a float is not allowed inside a container"));
                }
                build.flow.float(px(*extent, factor)?, (*side).into());
                parts.classes.push(Class::Float);
                parts.paragraphs.push(None);
                parts.content_items += 1;
            }
            FlowJson::Paragraph { lines, orphans, widows, break_inside, notes: calls, .. } => {
                if lines.is_empty() {
                    return Err(format!("flow item {index}: a paragraph needs at least one line"));
                }
                let mut spec = ParSpec { lines: vec![], notes: vec![], pending: vec![] };
                for line in lines {
                    let (extent, hyphen) = match line {
                        LineJson::Extent(extent) => (*extent, HyphenJson::None),
                        LineJson::Line { extent, hyphen } => (*extent, *hyphen),
                    };
                    spec.lines.push(LineSpec { extent: px(extent, factor)?, hyphen: hyphen.into() });
                }
                for call in calls {
                    let call_line = match call.after_line {
                        Some(line) => line as usize,
                        None => spec.lines.len() - 1,
                    };
                    if call_line >= spec.lines.len() {
                        return Err(format!(
                            "flow item {index}: a note is called by line {call_line}, but the paragraph has {} lines",
                            spec.lines.len()
                        ));
                    }
                    spec.pending.push(NoteDraft {
                        call_line,
                        extent: px(call.extent, factor)?,
                        policy: call.policy.into(),
                    });
                }
                parts.notes += spec.pending.len();
                let extents: Vec<f64> = spec.lines.iter().map(|line| line.extent).collect();
                let par_index = build.par_specs.len();
                build.par_specs.push(spec);
                build.flow.paragraph(&extents, *orphans, *widows, break_inside.avoid());
                if top {
                    parts.classes.push(Class::Content);
                    parts.paragraphs.push(Some(ParagraphIr { par_index, avoid_inside: break_inside.avoid() }));
                    parts.content_items += 1;
                }
            }
            FlowJson::Container { columns, column_fill, edges, break_inside, flow: inner } => {
                if *columns == 0 {
                    return Err(format!("flow item {index}: a container needs at least one column"));
                }
                let (inner_build, inner_parts) = build_flow(inner, factor, false)?;
                parts.notes += inner_parts.notes;
                let top_edge = px(edges.top, factor)?;
                let bottom_edge = px(edges.bottom, factor)?;
                // (a container takes its own paragraphs' numbers after the ones of this flow,
                // which is what `GalleyFlow::container` does with the service it merges)
                build.par_specs.extend(inner_build.par_specs);
                build.flow.container(inner_build.flow, *columns as usize, (*column_fill).into(), (top_edge, bottom_edge));
                if top {
                    parts.classes.push(Class::Content);
                    parts.paragraphs.push(None);
                    parts.content_items += 1;
                    if break_inside.avoid() {
                        parts.container_avoid.push(index);
                    }
                }
            }
        }
    }
    Ok((build, parts))
}

// ---------------------------------------------------------------- the service

/// The crate's [`GalleyService`], with the two things a fixture can say that a galley cannot: a
/// line that ends in a hyphen, and a footnote call in a paragraph.
///
/// Everything else — the extents, the containers and their fragments, the floats — is the galley's
/// own answer, unchanged: this wrapper exists so the harness can express the fixture schema without
/// touching the crate, not to reinterpret how a page is measured.
struct FixtureService {
    galley: GalleyService,
    paragraphs: Vec<ParSpec>,
}

impl LayoutService for FixtureService {
    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f64 {
        self.galley.extent(node, page_inline)
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, _page_inline: f32, _room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let spec = &self.paragraphs[par.0 as usize];
        // (the cut of a paragraph is the number of the line that follows it, as in `GalleyService`)
        let first = from.map_or(0, |cut| cut.0 as usize);
        spec.lines
            .iter()
            .enumerate()
            .skip(first)
            .map(|(line, line_spec)| ParLine {
                hyphen_limit: line_spec.hyphen,
                extent: line_spec.extent,
                end: Cut(line as u32 + 1),
                demerits: 0.0,
                badness: 0.0,
            })
            .collect()
    }

    fn footnote_calls(&self, par: ParId, from: Option<Cut>, to: Option<Cut>) -> Vec<FootnoteCall> {
        let Some(spec) = self.paragraphs.get(par.0 as usize) else {
            return vec![];
        };
        let first = from.map_or(0, |cut| cut.0 as usize);
        let end = to.map_or(spec.lines.len(), |cut| cut.0 as usize);
        spec.notes
            .iter()
            .filter(|note| note.call_line >= first && note.call_line < end)
            .map(|note| FootnoteCall { note: note.note, policy: note.policy })
            .collect()
    }

    fn float_extent(&mut self, float: BoxRef, page_inline: f32) -> f64 {
        self.galley.float_extent(float, page_inline)
    }

    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64 {
        self.galley.content_extent(root, inline)
    }

    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        self.galley.extent_in(root, node, inline)
    }

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.galley.lines_in(root, par, from, inline, room)
    }

    fn fragment(
        &mut self,
        container: BoxRef,
        from: Option<ContainerCut>,
        scope: Scope,
        room: Room,
    ) -> Rc<[Fragment]> {
        self.galley.fragment(container, from, scope, room)
    }

    fn container_floats(&mut self, container: BoxRef) -> Rc<[ContainerFloat]> {
        self.galley.container_floats(container)
    }

    fn take_workspace(&mut self) -> Workspace {
        self.galley.take_workspace()
    }

    fn return_workspace(&mut self, workspace: Workspace) {
        self.galley.return_workspace(workspace)
    }
}

// ---------------------------------------------------------------- the run

/// One run of the pipeline, with the places the pages start and end at, as the flow orders them.
struct Run {
    pages: Vec<PageFill>,
    /// Where each page starts, as the flow's positions (for writing a sequence back out).
    positions: Vec<Position>,
    /// Where each page ends, as the flow's positions.
    end_positions: Vec<Position>,
    /// The order ([`Position::order`]) of where each page starts.
    starts: Vec<(usize, u64)>,
    /// The number of each page from the solution (a forced break to a left or a right page
    /// leaves a number out).
    indices: Vec<usize>,
    /// The order ([`Position::order`]) of where each page ends.
    ends: Vec<(usize, u64)>,
    micros: u64,
}

/// What the pages were made from: the search, or a sequence that was given.
struct RunSource {
    solved: bool,
}

impl RunSource {
    fn name(&self) -> &'static str {
        if self.solved { "solved" } else { "given" }
    }
}

fn observe(kernel: &Kernel<'_>, solution: &Solution, pages: Vec<PageFill>) -> Run {
    let positions: Vec<Position> = solution.pages.iter().map(|page| kernel.position(page.at)).collect();
    let indices: Vec<usize> = solution.pages.iter().map(|page| page.index).collect();
    let end_positions: Vec<Position> = pages.iter().map(|fill| kernel.position(fill.end)).collect();
    Run {
        starts: positions.iter().map(|position| position.order()).collect(),
        ends: end_positions.iter().map(|position| position.order()).collect(),
        positions,
        end_positions,
        indices,
        pages,
        micros: 0,
    }
}

/// The pages the pinned objective considers the cheapest, in a kernel that the service answers.
fn solve(problem: &Problem, service: &mut FixtureService, objective: CssObjective) -> Result<Run, String> {
    let started = Instant::now();
    let mut kernel = Kernel::new(problem, service);
    let solution = ExactSolver::new(objective).solve(&mut kernel);
    let pages = kernel
        .realize(&solution)
        .map_err(|invalid| format!("the kernel does not accept the solution: {invalid:?}"))?;
    let mut run = observe(&kernel, &solution, pages);
    drop(kernel);
    run.micros = micros_since(started);
    Ok(run)
}

/// The pages that start where the given positions say, as the kernel numbers them, or an error
/// if no page of that kernel can end where the next one starts.
fn realize_given(problem: &Problem, service: &mut FixtureService, positions: &[Position]) -> Result<Run, String> {
    let started = Instant::now();
    let mut kernel = Kernel::new(problem, service);
    let mut starts: Vec<PageStart> = Vec::with_capacity(positions.len());
    let mut number = 0usize;
    // The floats and notes that wait are part of what a page start is: a page whose predecessor
    // left notes behind starts with a carry that the sequence does not spell out. It is the carry
    // of the page the kernel gives when the previous one ends where this one starts.
    let mut carry = FloatList::NONE;
    for (index, &position) in positions.iter().enumerate() {
        let at = kernel.intern(position);
        let start = PageStart { at, index: number, carry };
        if let Some(&next) = positions.get(index + 1) {
            let next_at = kernel.intern(next);
            let found = kernel.candidates(&start).iter().find(|fill| fill.end == next_at).copied();
            let fill = found.ok_or_else(|| {
                format!("page {index} of the given sequence cannot end where page {} starts ({next:?})", index + 1)
            })?;
            let after = kernel.next_page(&start, &fill).ok_or_else(|| {
                format!("page {index} of the given sequence cannot end where page {} starts ({next:?})", index + 1)
            })?;
            starts.push(start);
            carry = after.carry;
            number = after.index;
        } else {
            starts.push(start);
        }
    }
    let solution = Solution::new(starts);
    let pages = kernel
        .realize(&solution)
        .map_err(|invalid| format!("the kernel does not accept the given sequence: {invalid:?}"))?;
    let mut run = observe(&kernel, &solution, pages);
    drop(kernel);
    run.micros = micros_since(started);
    Ok(run)
}

fn micros_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}

// ---------------------------------------------------------------- the audit

#[derive(Debug, Serialize)]
struct GatesOut {
    conservation: ConservationOut,
    overflow: OverflowOut,
    avoid_inside: AvoidInsideOut,
    footnotes: FootnotesOut,
}

impl GatesOut {
    fn ok(&self) -> bool {
        self.conservation.ok && self.overflow.ok && self.avoid_inside.ok && self.footnotes.ok
    }
}

#[derive(Debug, Serialize)]
struct ConservationOut {
    /// Whether the pages chain end to end and every content item is placed exactly once.
    ok: bool,
    /// Whether each page ends where the next one starts, the first at the document start, the
    /// last at the document end.
    chain: bool,
    /// The number of items in the flow.
    items: usize,
    /// The number of items that must be placed exactly once (boxes, paragraphs, containers,
    /// floats).
    content_items: usize,
    /// The content items that no page has.
    unplaced: Vec<usize>,
    /// The content items that more than one page has.
    duplicated: Vec<usize>,
    /// Gaps that a page edge discarded (they take no room there; not a loss).
    gaps_discarded: usize,
    /// Breaks that no page window holds.
    breaks_unowned: usize,
}

#[derive(Debug, Serialize)]
struct OverflowOut {
    ok: bool,
    /// Pages that hold more than the content box, and whose page is not a single unbreakable item
    /// taller than the box.
    illegal: Vec<usize>,
    /// Pages that hold a single unbreakable item taller than the content box: CSS allows them.
    allowed: usize,
}

#[derive(Debug, Serialize)]
struct AvoidInsideOut {
    ok: bool,
    /// Pages that end inside a `break-inside: avoid` paragraph that would have fitted on a page.
    illegal: Vec<usize>,
    /// Pages that end inside such a paragraph that cannot fit on a page: legal, counted only.
    splits: usize,
}

#[derive(Debug, Serialize)]
struct FootnotesOut {
    ok: bool,
    policy_violations: u32,
}

#[derive(Debug, Serialize)]
struct StatsOut {
    mean: f64,
    variance: f64,
    stddev: f64,
    min: f64,
    max: f64,
    count: usize,
}

fn stats(values: &[f64]) -> Option<StatsOut> {
    if values.is_empty() {
        return None;
    }
    let count = values.len();
    let mean = values.iter().sum::<f64>() / count as f64;
    // (a second pass: `E[x^2] - mean^2` cancels badly when the values are close)
    let variance = values.iter().map(|value| (value - mean) * (value - mean)).sum::<f64>() / count as f64;
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some(StatsOut {
        mean: fixed(mean),
        variance: fixed(variance),
        stddev: fixed(variance.max(0.0).sqrt()),
        min: fixed(min),
        max: fixed(max),
        count,
    })
}

#[derive(Debug, Serialize)]
struct CostOut {
    overflows: u32,
    avoided_breaks: u32,
    orphans_and_widows: u32,
    footnote_policy_violations: u32,
    footnote_start_delay: u32,
    pages: u32,
    footnotes: u32,
    slack: u128,
}

impl From<CssCost> for CostOut {
    fn from(cost: CssCost) -> CostOut {
        CostOut {
            overflows: cost.overflows,
            avoided_breaks: cost.avoided_breaks,
            orphans_and_widows: cost.orphans_and_widows,
            footnote_policy_violations: cost.footnote_policy_violations,
            footnote_start_delay: cost.footnote_start_delay,
            pages: cost.pages,
            footnotes: cost.footnotes,
            slack: cost.slack,
        }
    }
}

#[derive(Debug, Serialize)]
struct MetricsOut {
    page_count: usize,
    empty_pages: usize,
    orphans: u32,
    widows: u32,
    avoided_breaks: u32,
    hyphen_end_pages: u32,
    overflow_pages: u32,
    overflow_pages_allowed: u32,
    footnote_policy_violations: u32,
    footnote_start_delay: u32,
    footnote_splits: u32,
    last_page_fill: f64,
    fill: Option<StatsOut>,
    fill_without_last: Option<StatsOut>,
    slack: Option<StatsOut>,
    cost: CostOut,
}

#[derive(Debug, Serialize)]
struct PageStatOut {
    page: usize,
    /// The number from the solution: a forced break to a left or a right page leaves one out.
    number: usize,
    /// Where the page starts: the item, the cut if it starts inside a paragraph, and the cut of a
    /// container if it starts inside one. This is what a page sequence for `--pages` is written
    /// from (`--emit-pages` writes it).
    start_item: usize,
    start_cut: Option<u32>,
    start_waiting: Option<u32>,
    start_position: &'static str,
    /// Where the page ends, the same way.
    end_item: usize,
    end_cut: Option<u32>,
    end_waiting: Option<u32>,
    end_position: &'static str,
    used: f64,
    block: f64,
    fill: f64,
    /// The room that costs: `null` for the last page and for a page that ends at a forced break.
    slack: Option<f64>,
    end_kind: &'static str,
    hyphen_end: &'static str,
    orphan: bool,
    widow: bool,
    overflow: bool,
}

#[derive(Debug, Serialize)]
struct RuntimeOut {
    parse: u64,
    solve: u64,
    solve_min: u64,
    total: u64,
    repeats: u32,
}

#[derive(Debug, Serialize)]
struct FixtureOut {
    name: String,
    schema: u32,
    items: usize,
    content_items: usize,
    /// The footnote calls the fixture declares (0 when the service is what is missing).
    notes: usize,
}

#[derive(Debug, Serialize)]
struct PageOut {
    width: f64,
    height: f64,
    top: f64,
    right: f64,
    bottom: f64,
    left: f64,
    inline_size: f64,
    block_size: f64,
    unit: &'static str,
    rtl: bool,
}

#[derive(Debug, Serialize)]
struct ObjectiveOut {
    kind: &'static str,
    /// The objective is the crate's, at its own constants; nothing here tunes it.
    pinned: bool,
    line_tolerance: f64,
    slack_exponent: f64,
}

#[derive(Debug, Serialize)]
struct MetricsFile {
    schema: u32,
    tool: &'static str,
    fixture: FixtureOut,
    page: PageOut,
    objective: ObjectiveOut,
    source: &'static str,
    gates_ok: bool,
    gates: GatesOut,
    metrics: MetricsOut,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_us: Option<RuntimeOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    page_stats: Option<Vec<PageStatOut>>,
}

/// The audit of one run, against the pinned objective.
fn audit(built: &Built, problem: &Problem, run: &Run, objective: &CssObjective) -> (GatesOut, MetricsOut, Vec<PageStatOut>) {
    let items = problem.items.len();
    let pages = &run.pages;

    // -- the places the pages take: every item that a page window holds
    let mut covered = vec![0u32; items];
    for page in 0..pages.len() {
        let (start_item, start_ord) = run.starts[page];
        let (end_item, end_ord) = run.ends[page];
        // a page holds `Item(j)` iff `start <= Item(j) < end`, in the flow's order
        let low = if start_ord == 0 { start_item } else { start_item + 1 };
        let high = if end_ord == 0 { end_item } else { end_item + 1 };
        for count in covered.iter_mut().take(high.min(items)).skip(low) {
            *count += 1;
        }
    }

    let mut unplaced = vec![];
    let mut duplicated = vec![];
    let mut gaps_discarded = 0;
    let mut breaks_unowned = 0;
    for (index, class) in built.classes.iter().enumerate() {
        match class {
            Class::Content | Class::Float => match covered[index] {
                0 => unplaced.push(index),
                1 => {}
                _ => duplicated.push(index),
            },
            Class::Gap => {
                if covered[index] == 0 {
                    gaps_discarded += 1;
                }
            }
            Class::Break => {
                if covered[index] == 0 {
                    breaks_unowned += 1;
                }
            }
        }
    }

    let mut chain = pages.len() == run.starts.len();
    if chain {
        if pages.is_empty() {
            // (no items: no pages at all is a chain, too)
            chain = items == 0;
        } else {
            let first_ok = run.starts.first().is_some_and(|&start| start == problem.start.order());
            let last_ok = run.ends.last().is_some_and(|&end| end == (items, 0));
            chain = first_ok && last_ok;
            if chain {
                for page in 1..pages.len() {
                    if run.starts[page] != run.ends[page - 1] {
                        chain = false;
                        break;
                    }
                }
            }
        }
    }

    let conservation = ConservationOut {
        ok: chain && unplaced.is_empty() && duplicated.is_empty(),
        chain,
        items,
        content_items: built.content_items,
        unplaced,
        duplicated,
        gaps_discarded,
        breaks_unowned,
    };

    // -- overflow, and breaks inside things that asked to be kept whole
    let mut illegal_overflow = vec![];
    let mut allowed_overflow: u32 = 0;
    let mut overflow_pages = 0;
    let mut orphans = 0;
    let mut widows = 0;
    let mut avoided_breaks = 0;
    let mut hyphen_end_pages = 0;
    let mut footnote_policy_violations = 0;
    let mut footnote_start_delay = 0;
    let mut footnote_splits = 0;
    let mut fills = vec![];
    let mut slacks = vec![];
    let mut page_stats = vec![];
    let mut illegal_avoid = vec![];
    let mut avoid_splits = 0;

    for (page, fill) in pages.iter().enumerate() {
        let block = f64::from(fill.spec.block_size);
        let used = f64::from(fill.used);
        if used > block + EPS {
            overflow_pages += 1;
            if fill.overflow {
                allowed_overflow += 1;
            } else {
                illegal_overflow.push(page);
            }
        }
        orphans += u32::from(fill.orphan_violation);
        widows += u32::from(fill.widow_violation);
        avoided_breaks += u32::from(fill.end_kind == BreakKind::Avoid);
        hyphen_end_pages += u32::from(fill.hyphen_end != HyphenLimit::None);
        footnote_policy_violations += fill.footnote_policy_violations;
        footnote_start_delay += fill.footnote_start_delay;
        footnote_splits += fill.footnote_penalty;

        let fill_ratio = if block > 0.0 { used / block } else { 0.0 };
        fills.push(fixed(fill_ratio));
        let is_last_page = page + 1 == pages.len();
        let slack = (!is_last_page && !fill.end_kind.is_forced()).then(|| fixed((block - used).max(0.0)));
        if let Some(slack) = slack {
            slacks.push(slack);
        }

        // a page that ends inside a paragraph: is it one that asked to be kept whole?
        let (end_item, end_ord) = run.ends[page];
        if end_ord > 0 {
            if let Some(Some(paragraph)) = built.paragraphs.get(end_item) {
                let extent = built.par_specs.get(paragraph.par_index).map_or(0.0, ParSpec::extent);
                if paragraph.avoid_inside {
                    avoid_splits += 1;
                    if extent <= block + EPS {
                        illegal_avoid.push(page);
                    }
                }
            }
        }

        let start = run.positions.get(page).copied().unwrap_or(Position::Item(0));
        let (start_item, start_cut, start_waiting, start_position) = describe(start);
        let end = run.end_positions.get(page).copied().unwrap_or(Position::Item(items));
        let (end_item, end_cut, end_waiting, end_position) = describe(end);
        page_stats.push(PageStatOut {
            page,
            number: run.indices.get(page).copied().unwrap_or(page),
            start_item,
            start_cut,
            start_waiting,
            start_position,
            end_item,
            end_cut,
            end_waiting,
            end_position,
            used: fixed(used),
            block: fixed(block),
            fill: fixed(fill_ratio),
            slack,
            end_kind: kind_name(fill.end_kind),
            hyphen_end: hyphen_name(fill.hyphen_end),
            orphan: fill.orphan_violation,
            widow: fill.widow_violation,
            overflow: fill.overflow,
        });
    }

    let gates = GatesOut {
        conservation,
        overflow: OverflowOut { ok: illegal_overflow.is_empty(), illegal: illegal_overflow, allowed: allowed_overflow as usize },
        avoid_inside: AvoidInsideOut { ok: illegal_avoid.is_empty(), illegal: illegal_avoid, splits: avoid_splits },
        footnotes: FootnotesOut { ok: footnote_policy_violations == 0, policy_violations: footnote_policy_violations },
    };

    // -- the cost, from the same functions the solver minimised, page by page
    let mut cost = objective.zero();
    for (page, fill) in pages.iter().enumerate() {
        if let Some(page_cost) = objective.page_cost(fill, page + 1 == pages.len()) {
            cost = objective.combine(&cost, &page_cost, page);
        }
    }

    let without_last = pages.len().saturating_sub(1);
    let metrics = MetricsOut {
        page_count: pages.len(),
        empty_pages: run.starts.len().saturating_sub(pages.len()),
        orphans,
        widows,
        avoided_breaks,
        hyphen_end_pages,
        overflow_pages,
        overflow_pages_allowed: allowed_overflow,
        footnote_policy_violations,
        footnote_start_delay,
        footnote_splits,
        last_page_fill: fills.last().copied().unwrap_or(0.0),
        fill: stats(&fills),
        fill_without_last: stats(&fills[..without_last]),
        slack: stats(&slacks),
        cost: cost.into(),
    };

    (gates, metrics, page_stats)
}

/// The item, the cut and the kind of a position, for the per-page report.
fn describe(position: Position) -> (usize, Option<u32>, Option<u32>, &'static str) {
    match position {
        Position::Item(item) => (item, None, None, "item"),
        Position::InParagraph { item, cut } => (item, Some(cut.0), None, "paragraph"),
        Position::InContainer { item, cut } => (item, cut.cut.map(|cut| cut.0), cut.waiting, "container"),
    }
}

fn kind_name(kind: BreakKind) -> &'static str {
    match kind {
        BreakKind::Allowed => "allowed",
        BreakKind::Avoid => "avoid",
        BreakKind::Unwanted => "unwanted",
        BreakKind::Forced => "forced",
        BreakKind::ForcedLeft => "forced-left",
        BreakKind::ForcedRight => "forced-right",
    }
}

fn hyphen_name(limit: HyphenLimit) -> &'static str {
    match limit {
        HyphenLimit::None => "none",
        HyphenLimit::Spread => "spread",
        HyphenLimit::Page => "page",
        HyphenLimit::Column => "column",
    }
}

/// A float rounded to six decimals, without a negative zero.
fn fixed(value: f64) -> f64 {
    let rounded = (value * 1e6).round() / 1e6;
    if rounded == 0.0 { 0.0 } else { rounded }
}

// ---------------------------------------------------------------- main

fn run(args: &Args, started: Instant) -> Result<(), String> {
    let path = args.fixture.as_deref().unwrap_or("-");
    let source = read(path)?;
    let fixture: FixtureJson =
        serde_json::from_str(&source).map_err(|error| format!("{path}: not a fixture of schema {SCHEMA}: {error}"))?;
    let parse_micros = micros_since(started);

    if fixture.schema != SCHEMA {
        return Err(format!("{}: schema {} — this binary reads schema {SCHEMA}", fixture.name, fixture.schema));
    }
    if fixture.name.trim().is_empty() {
        return Err("the fixture has no name".into());
    }
    if fixture.objective.kind != "css" {
        return Err(format!("objective.kind {}: only `css` is known", fixture.objective.kind));
    }
    // The objective is the yardstick, not a knob: a fixture may state the values it was authored
    // against, and only the crate's own values are accepted.
    if let Some(tolerance) = fixture.objective.line_tolerance {
        if tolerance != CssObjective::LINE_TOLERANCE {
            return Err(format!(
                "objective.line_tolerance {tolerance}: the objective is pinned to {}. This harness does not tune it.",
                CssObjective::LINE_TOLERANCE
            ));
        }
    }
    if let Some(exponent) = fixture.objective.slack_exponent {
        if exponent != SLACK_EXPONENT {
            return Err(format!(
                "objective.slack_exponent {exponent}: the objective is pinned to {SLACK_EXPONENT}. This harness does not tune it."
            ));
        }
    }
    let rtl = fixture.objective.rtl.unwrap_or(fixture.page.rtl);

    // -- the page
    let factor = fixture.page.unit.factor();
    let width = px(fixture.page.width, factor)?;
    let height = px(fixture.page.height, factor)?;
    let margins = &fixture.page.margins;
    let top = px(margins.top, factor)?;
    let right = px(margins.right, factor)?;
    let bottom = px(margins.bottom, factor)?;
    let left = px(margins.left, factor)?;
    let inline_size = width - left - right;
    let block_size = height - top - bottom;
    if inline_size <= 0.0 || block_size <= 0.0 {
        return Err(format!(
            "the content box is empty: {width} x {height} px with margins {left}/{right}/{top}/{bottom}"
        ));
    }
    let spec = PageSpec { inline_size: inline_size as f32, block_size: block_size as f32 };

    let mut table = PageTable::uniform(spec);
    table.rtl = rtl;
    if let Some(area) = &fixture.page.footnote_area {
        let overhead = px(area.overhead, factor)? as f32;
        let max_content_height = match area.max_content_height {
            Some(height) => Some(px(height, factor)? as f32),
            None => None,
        };
        let inline = inline_size as f32;
        table = table.with_footnote_area(move |_, _| {
            Some(FootnoteArea { inline_size: inline, overhead, max_content_height })
        });
    }

    // -- the flow
    let (build, parts) = build_flow(&fixture.flow, factor, true)?;
    let mut built = Built {
        flow: build.flow,
        classes: parts.classes,
        paragraphs: parts.paragraphs,
        par_specs: build.par_specs,
        container_avoid: parts.container_avoid,
        content_items: parts.content_items,
        notes: parts.notes,
    };

    let flow = std::mem::take(&mut built.flow);
    let (mut problem, mut galley) = flow.finish(table);
    for &index in &built.container_avoid {
        if let Some(Item::Container { avoid_inside, .. }) = problem.items.get_mut(index) {
            *avoid_inside = true;
        }
    }
    if built.classes.len() != problem.items.len() {
        return Err(format!(
            "internal: the flow has {} items but was described with {}",
            problem.items.len(),
            built.classes.len()
        ));
    }
    // The specs must be numbered as the service numbers its paragraphs, or `lines` would answer
    // for the wrong paragraph. A container merges its paragraphs' numbers into this flow, so check
    // every top-level paragraph against the item the problem has.
    for (index, paragraph) in built.paragraphs.iter().enumerate() {
        if let Some(paragraph) = paragraph {
            if let Some(Item::Paragraph { id, .. }) = problem.items.get(index) {
                if id.0 as usize != paragraph.par_index {
                    return Err(format!(
                        "internal: flow item {index} is paragraph {} but the service numbers it {}",
                        paragraph.par_index, id.0
                    ));
                }
            }
        }
    }
    if let Some(max_pages) = fixture.max_pages {
        problem = problem.with_page_limit(max_pages);
    }

    // -- the pinned objective
    let objective = CssObjective { rtl, line_tolerance: CssObjective::LINE_TOLERANCE, columns: None };

    // -- the boxes of the notes, which the service answers `float_extent` for
    let mut note_boxes: Vec<BoxRef> = vec![];
    for spec in &built.par_specs {
        for draft in &spec.pending {
            note_boxes.push(galley.add_float(draft.extent));
        }
    }
    let mut taken = 0;
    for spec in &mut built.par_specs {
        spec.notes = spec
            .pending
            .iter()
            .map(|draft| {
                let note = note_boxes[taken];
                taken += 1;
                NoteSpec { call_line: draft.call_line, note, policy: draft.policy }
            })
            .collect();
    }
    let mut service = FixtureService { galley, paragraphs: built.par_specs.clone() };

    // -- the pages: searched, or given
    let given = match args.pages.as_deref() {
        Some(pages_path) => {
            let pages_source = read(pages_path)?;
            let sequence: PageSequenceJson = serde_json::from_str(&pages_source)
                .map_err(|error| format!("{pages_path}: not a page sequence: {error}"))?;
            if sequence.pages.is_empty() {
                return Err(format!("{pages_path}: the page sequence is empty"));
            }
            Some(sequence.pages.iter().map(PagePositionJson::position).collect::<Vec<Position>>())
        }
        None => None,
    };
    let source = RunSource { solved: given.is_none() };

    let mut last: Option<Run> = None;
    let mut solve_min = u64::MAX;
    for _ in 0..args.repeat {
        let run = match &given {
            Some(positions) => realize_given(&problem, &mut service, positions)?,
            None => solve(&problem, &mut service, objective)?,
        };
        solve_min = solve_min.min(run.micros);
        last = Some(run);
    }
    let run = last.ok_or("the pipeline did not run")?;

    if let Some(path) = args.emit_pages.as_deref() {
        let sequence = PageSequenceOut { pages: run.positions.iter().map(|&position| position.into()).collect() };
        let mut text =
            serde_json::to_string_pretty(&sequence).map_err(|error| format!("cannot write the pages: {error}"))?;
        text.push('\n');
        std::fs::write(path, text).map_err(|error| format!("cannot write {path}: {error}"))?;
    }

    let (gates, metrics, page_stats) = audit(&built, &problem, &run, &objective);
    let total_micros = micros_since(started);

    let output = MetricsFile {
        schema: SCHEMA,
        tool: "paginate_harness",
        fixture: FixtureOut {
            name: fixture.name.clone(),
            schema: fixture.schema,
            items: problem.items.len(),
            content_items: built.content_items,
            notes: built.notes,
        },
        page: PageOut {
            width: fixed(width),
            height: fixed(height),
            top: fixed(top),
            right: fixed(right),
            bottom: fixed(bottom),
            left: fixed(left),
            inline_size: fixed(inline_size),
            block_size: fixed(block_size),
            unit: fixture.page.unit.name(),
            rtl,
        },
        objective: ObjectiveOut {
            kind: "css",
            pinned: true,
            line_tolerance: CssObjective::LINE_TOLERANCE,
            slack_exponent: SLACK_EXPONENT,
        },
        source: source.name(),
        gates_ok: gates.ok(),
        gates,
        metrics,
        runtime_us: (!args.no_runtime).then_some(RuntimeOut {
            parse: parse_micros,
            solve: run.micros,
            solve_min,
            total: total_micros,
            repeats: args.repeat,
        }),
        page_stats: args.per_page.then_some(page_stats),
    };

    let mut text = serde_json::to_string_pretty(&output).map_err(|error| format!("cannot write the metrics: {error}"))?;
    text.push('\n');
    match args.out.as_deref() {
        Some(path) => std::fs::write(path, text).map_err(|error| format!("cannot write {path}: {error}"))?,
        None => print!("{text}"),
    }
    Ok(())
}

fn read(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut source = String::new();
        std::io::stdin().read_to_string(&mut source).map_err(|error| format!("stdin: {error}"))?;
        return Ok(source);
    }
    std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))
}
