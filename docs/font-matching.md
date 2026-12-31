# Font matching: specification

Status: draft, for discussion. The rules (S1, G1, ...) say how fonts are to be chosen. The code does
not follow all of them yet: "Where the code differs" lists every difference that is known, and
"Decisions to make" the rules that are proposals. When a rule and the code disagree and the
difference is not listed, one of them has a bug.

The base is [CSS Fonts 4](https://drafts.csswg.org/css-fonts-4/) §5 (editor's draft of 30 December
2026). This document does not repeat it. It says what CSS leaves to the user agent, which is most of
what happens once `font-family` runs out: which fonts exist, what the generic families are, and the
"installed font fallback procedure", whose result "can vary across user agents".

## Goals

1. **The same document gives the same fonts.** Which fonts a text gets depends on the document, on
   what the caller passes (`--font-dir`, `--no-system-fonts`) and on the version of Umbruch. The
   fonts that happen to be installed matter only if the document names a font that it does not
   bring, or has a character that no other font has.
2. **What CSS defines is done as CSS defines it.**
3. **The font of a text depends on the text alone**: not on the rest of the document, nor on the
   order in which it is laid out.
4. **Installed fonts are looked at only if a rule needs them.** Finding them means opening every font
   file (#176). This follows from goal 1 and is not an optimization with rules of its own: a
   lookup that can do without the installed fonts must not depend on them either.

Not a goal: to look like the other programs on the machine. The generic families are not the ones that
the system prefers.

## Terms

- A **face** is one font of a font file; a **family** is the set of faces with a family name.
- The **description** of a text is its `font-family` list, its language and the rest of what the font
  properties ask for (weight, width, style, variations, optical size): `FallbackKey`.
- A **cluster** is a grapheme cluster with the script it is itemized as (`segment::cluster_spans`).
- A font **renders** a cluster if shaping the cluster with it gives no missing glyph (glyph 0). It is
  not enough, and not necessary, that its `cmap` has the characters: HarfBuzz composes and
  decomposes canonically equivalent sequences.
- A **document name** is a family name in the style sheets (also one that the caller adds with
  `Engine::set_stylesheet`), the attributes or the SVG images of the document. An **engine name** is
  one that Umbruch supplies: the families behind the generic keywords, the tables in
  `fallback_data.rs`, the math and emoji families, the targets of aliases.
  The user agent style sheet uses generic keywords only, so it has no names of either kind.

The difference between document names and engine names carries most of this specification. A
document that says `"Noto Serif"` asks for that font. A document that says `serif` and contains a `Ж`
does not ask for a font by its name, and has no reason to expect that installing one changes the page.

## Sources

| Source | Contents | Known without a scan |
| --- | --- | --- |
| document | faces of `@font-face` rules | yes |
| supplied | fonts in the directories of `--font-dir` | yes |
| built-in | fonts in the binary | yes |
| installed | fonts of the system; empty with `--no-system-fonts` | no |

The supplied and the built-in fonts together are the **base fonts**. What is built in depends on how
Umbruch was built: the release binaries and the Python package have the Noto fonts (`embedded-fonts`), the
WebAssembly module and a plain `cargo build` do not. Goal 1 holds for each kind of build, not between
them.

- **S1, document names.** If the document defines the family with `@font-face`, the family consists of
  those faces and nothing else, even if none of them could be loaded (CSS Fonts 4 §5.2). Otherwise it
  consists of the supplied, installed and built-in faces of that name together. Of faces that match
  equally well, a supplied one comes before an installed one, and that before a built-in one.
- **S2, engine names.** They never refer to the faces of the document. A lookup says whether it is
  among the base fonts or among the installed ones (see C2); in the base fonts, a supplied face comes
  before a built-in one that matches equally well.
- **S3, aliases.** Helvetica, Arial, Times, Times New Roman, Courier and Courier New are document
  names (S1). If there is no such family, they stand for the engine name of the matching TeX Gyre
  family in the base fonts.
- **S4, names** are compared without regard to case, by Unicode default caseless matching, and against
  all localized family names of a font (CSS Fonts 4 §5.1).
- **S5, order.** Whatever is taken "first" among installed fonts is first by path and then by index in the
  file, not in the order in which the file system lists a directory. Supplied fonts are in the order
  of the `--font-dir` options, and then the same.

By S1 a document name always looks at the installed fonts, also if there is a built-in family of
that name: the installed one can have more weights and characters, and the document asked for it.

## Generic families

- **G1.** `serif`, `sans-serif` and `monospace` are the engine names TeX Gyre Termes, TeX Gyre Heros and
  TeX Gyre Cursor in the base fonts. So they are never looked up among the installed fonts, are not
  redefined by an `@font-face` rule that has the name of a TeX Gyre font, and can be replaced with
  `--font-dir`.
- **G2.** `system-ui`, `ui-sans-serif` and `ui-rounded` are `sans-serif`, `ui-serif` is `serif` and
  `ui-monospace` is `monospace`.
- **G3.** `math` is the list of the math families (M1).
- **G4.** `cursive`, `fantasy` and `generic(...)` have no font, and are skipped in the list, which CSS
  allows for all but the families in G1. SVG text does the same.
- **G5.** The keywords are keywords only without quotes: `"serif"` is a document name.
- **G6.** If no family of the list exists, the primary font is that of `sans-serif`. Otherwise this has no
  effect: it is not an entry of the list for the chain (C1) or the design of the text (C3).

## The face of a family

- **F1.** The faces of a family are narrowed down by width, then style, then weight, as CSS Fonts 4 §5.2
  says, with the same code for all sources. An installed or built-in face has the values of its
  tables, and a variable font the ranges of its axes.
- **F2.** Of faces of the document that match equally well, the later rule wins; of others, S1 and S5
  decide.
- **F3.** A variable font is used as the instance that the description asks for (`font_matching.rs`),
  except in SVG text and formulas, which use the default instance.
- **F4.** Nothing is synthesized: if the family has no bold or italic face, the nearest face is used as
  it is.
- **F5, `unicode-range`.** Faces of the document that are equal but for their `unicode-range` are one
  composite face, and a face is not used for characters outside of its range.
- **F6, `local()`** finds one face by its PostScript name or full name, in the order supplied,
  installed, built-in. It does not find families, and aliases do not apply (CSS Fonts 4 §4.3.3.1).

## The primary font

- **P1.** The primary font of a description is the face of the first family in the list that exists. It
  does not depend on the text. It is what CSS calls the first available font. (With F5: the first
  whose range has U+0020.)
- **P2.** The primary font gives the metrics of the line and the units `ex`, `ch` and `ic`. For these it is
  the primary font of the computed style of the element, wherever `font-family` is declared.

By G6 there always is one.

## The fallback chain

The chain of a description and a script is a list of fonts. Every cluster gets the first font of the
chain that renders it.

- **C1.** The chain has these parts, in this order:

  1. **The list.** The families of `font-family` in order, starting with the primary font. A generic
     family stands for the families for the script in its design (`script_families`), in the base
     fonts, and then for its own font (G1).
  2. **The tail in the base fonts.** The families for the script in the design of the text, then in
     the designs that replace it; the generic family of the design; for serif text the general serif
     families; the general families; `sans-serif` and `serif`; DejaVu Sans.
  3. **The tail in the installed fonts.** The families for the script of the generic families in the
     list, and then those of part 2 again.
  4. **The query.** The installed font that the system finds for the first character that is left, in
     the weight, style and language of the description (fontconfig). It is repeated for the next
     character that is left.

- **C2.** Parts 3 and 4 are reached only by clusters that no font of parts 1 and 2 renders (decision 1).
  They, S1, F6, E1 and M1 are the only rules that look at the installed fonts.
- **C3, design.** The design of a text (serif, sans-serif or monospace) is the one of the first generic
  family in its list, and without one that of the primary font by its `OS/2` table
  (`CLASS_CORRECTIONS` corrects the tables that are wrong).
- **C4, language.** Han characters take the families for the language of the text, and then the
  others (`cjk_variants`); a font with several regional forms gets the language from the shaper.
- **C5, holes.** Within a run of one script, the clusters that are left form holes. A hole is shaped as
  a whole with the next font of the chain, with the text around it as context. The font keeps the
  clusters that it renders, and the others are the holes for the next font. The clusters that an
  earlier font renders stay in that font, also between two holes.
- **C6, nothing renders the cluster.** It is set in the first font of the chain that has its base
  character (the first character that needs a glyph), or else in the primary font. What is missing
  is reported (`MissingGlyphs`).
- **C7, characters without a glyph** (controls, joiners, the soft hyphen: `segment::needs_font`) take the
  font of the cluster in front of them and never cause a lookup.
- **C8, variation selectors.** If no font in part 1 has the variation, the rest of the chain is searched
  for the sequence before the selector is ignored (CSS Fonts 4 §5.3). This does not apply to U+FE0E
  and U+FE0F, which choose the presentation (E1).
- **C9, private use.** A private use character is only set in the families that the document names, not in
  a generic family and not in parts 2 to 4. If none of them has it, it is missing (CSS Fonts 4 §5.4).
- **C10, one algorithm.** Text that has no runs of its own (hyphens, margin boxes) gets the fonts that it
  would get if it had them.
- **C11, only what is drawn.** Characters that are not drawn with a font cause no lookup: the `▪` and `◦`
  of list markers are drawn as shapes, and a text in which no word can be hyphenated needs no hyphen.
- **C12, limits.** A font has at most 32 fallback fonts for a description, and a document at most 256
  fonts. Beyond that a cluster is set in the primary font, with a warning.

Goal 3 holds up to C5: the font of a cluster can depend on the clusters next to it in its hole,
because shaping can form a ligature with them.

### Emoji

- **E1.** A cluster in emoji presentation (UTS #51, `segment::is_emoji_cluster`) takes, before the chain:
  the primary font, if it has colour glyphs and renders the cluster; then the first family with
  colour glyphs that the document names and that renders it; then the engine names in
  `EMOJI_FAMILIES`, first in the base fonts and then in the installed ones. Otherwise it goes
  through the chain like other text.
- **E2.** Only fonts with a `COLR` table count as fonts with colour glyphs (#157 is about bitmaps).

### Formulas

- **M1.** The font of a formula is the first family in its list that has a `MATH` table. After the list
  come the engine names STIX Two Math and Latin Modern Math, by C1 parts 2 and 3. If there is none,
  it is the primary font.
- **M2.** The user agent style sheet says `math { font-family: math }`.

### SVG

- **V1.** SVG text follows the same rules, with the fonts of the document that the image is in. Its
  default family is `serif`.
- **V2.** An SVG image without text causes no lookup.

## When the installed fonts are scanned

This follows from the rules, and is what a test can check from the outside.

| The document has | Scan |
| --- | --- |
| only generic families, and characters that the base fonts have | no |
| `@font-face` rules with `url()` sources, and uses those families | no |
| formulas, and names no font for them | no |
| SVG images whose text follows these rows, or that have none | no |
| a private use character in a generic family | no |
| a family name that it does not define, also if a built-in family or an alias has it | yes |
| `local()` | yes |
| a character that no base font has | yes |

## Example

`<p lang="ja" style="font-family: Inter, serif">Größe ✓ 漢字</p>`, in a release build:

| Cluster | Chain | Font |
| --- | --- | --- |
| `Größe` | Inter is a document name (S1): scan | Inter if installed, else TeX Gyre Termes |
| `✓` | Inter, Termes; part 2: DejaVu Sans | Inter if it has it, else DejaVu Sans |
| `漢字` | Inter, Termes; part 2: Noto Sans CJK JP | Noto Sans CJK JP, also if Noto Serif CJK JP is installed (decision 1) |

Without `Inter` in the list there is no scan, and the result is the same on every machine.

## An implementation

Not part of the specification. There are two font databases per document, `base` and `full`. `base` has
the document, supplied and built-in faces. `full` is a clone of it to which the installed faces are
added, made when a rule first needs them. A `fontdb::ID` stays valid in a clone, and faces that are
added later get new ones (checked with fontdb 0.24, also after faces were removed), so an ID of
`base` means the same face in `full`. Therefore nothing has to translate IDs, and an SVG image can
start with `base` and go on with `full`: `usvg` hands its database to the font selector as a
`&mut Arc<Database>`. The hook that shapes the text (`TextShaper`) does not get it yet, but needs it
for fallback fonts.

`fontdb::Database::query` takes the first of equal faces, and `base` comes first in `full`. The
order in S1 thus has to be made by F1 and F2, not by the order of insertion.

#453 has part of this (G1 without a scan) with a separate database for the generic families, whose IDs
do not mean anything elsewhere.

## Where the code differs

As of master at 4b2fbaf2. "Seen" means that a test document showed it, in a build with
`embedded-fonts`; the others are read from the code.

| Rule | Today | |
| --- | --- | --- |
| C1, C2 | The chain is one list, and every name in it is looked up among all fonts. So the first character that the primary font lacks needs the installed fonts, and they win. | Seen: `Привет` in `serif` is set in DejaVu Serif if that is installed and in DejaVu Sans if not; `漢字` in `serif` with `lang="ja"` in Noto Serif CJK JP or Noto Sans CJK JP |
| C1, S3 | In the tail the generic family comes after the general families. For serif text it is found before, because `SERIF_FAMILIES` has "Times New Roman" and the alias applies. | Seen: `Hello` in `font-family: "Noto Naskh Arabic"` is DejaVu Serif if that is installed, else TeX Gyre Termes. By C1 it is TeX Gyre Termes |
| G1 | An installed TeX Gyre font is used for the generic families. #453 changes this, except if there is a `--font-dir`, even an empty one. | Seen |
| S1 | An installed face comes before a supplied one that matches equally well. | Seen |
| S2, G1 | Faces of the document are used for engine names. | Seen: an `@font-face` rule for `"DejaVu Sans"` sets the `✓` of `sans-serif` text, and one for `"TeX Gyre Heros"` all of it |
| S3 | An alias is looked up among all fonts, so `Arial` is an installed TeX Gyre Heros. | Seen |
| S4 | Names are compared by their lowercase forms, which is not caseless matching (`ß` and `SS`). | |
| S5 | `fontdb` takes the first of equal faces in the order of `read_dir`. | Two copies of a font: the file system decides |
| G2, G3 | The keywords are taken for names. | `system-ui` is searched for among the installed fonts |
| G4 | `generic(...)` makes the whole declaration invalid. SVG text takes `cursive` and `fantasy` for `sans-serif`. | Seen: `cursive, monospace` is monospaced in HTML and sans-serif in SVG |
| G5 | SVG text takes `"monospace"` in quotes for the keyword. | Seen |
| F1 | `best_face` matches the faces of the document, `fontdb` all others, with other rules for weights from 400 to 500 and without ranges. | Seen: weight 450 of Inter is Regular if Inter is installed and Medium if the same files are in `@font-face` rules |
| F5 | `unicode-range` is ignored, and the last of equal faces is used for all characters. | Seen. A family that is divided into files by range, as web font services do it, has the characters of its last file only |
| F6 | `local()` also finds families and aliases, and no full names. | Seen: `local("Helvetica")` is TeX Gyre Heros |
| C8 | Variation selectors are not looked at when a font is chosen. | |
| C9 | Private use characters go through the whole chain. | Seen: U+F0B7 in `serif` gets a glyph of Unifont Sample |
| C10 | Text without runs gets its fonts by their `cmap`, not by shaping (`find_fallback`). | |
| C11 | The `▪` of a list marker is looked up, though it is drawn as a shape, and a `-` for every text whose primary font has none. | Seen for the `-`: Arabic text without hyphens |
| P2 | `ex`, `ch` and `ic` are measured without the faces of the document and the supplied ones (`unit_metric_ratios` uses `FontContext::system`), and always scan. | Seen: `1ch` in a family from `@font-face` is that of `sans-serif`, 0.56em instead of 0.63em |
| P2 | They are resolved while the cascade is applied, with the `font-family` that is known by then. | Seen: `div { width: 1ch; font-family: monospace }` is 0.56em wide, and 0.6em if the declarations are swapped |
| E1 | Only the primary font and `EMOJI_FAMILIES` are asked, installed fonts first. | Seen: in `serif, MyEmoji` the second family is ignored |
| G6, V1 | SVG text has `sans-serif` at the end of its list, and so its design is sans-serif if the list has no generic family. | Seen: Hebrew in `font-family: "TeX Gyre Termes"` is Noto Serif Hebrew in HTML and Noto Sans Hebrew in SVG |
| M1, M2 | The user agent style sheet names the math fonts, so they are looked up like document names. `MATH_FAMILIES` has them in the other order. | |
| V2 | Every SVG image gets the database with the installed fonts. | |

`features.md` says that `embedded-fonts` is a default feature of the crate; `Cargo.toml` does not have
it in `default`.

## Decisions to make

1. **Built-in fonts before installed fonts of a better design (C2).** This is the rule with a price. Where
   the only built-in font for a script is a sans-serif one, `serif` text in it is no longer set in an
   installed serif font. These are Cyrillic, polytonic Greek and some symbols such as `↦` (TeX Gyre
   Termes does not have them); the Indic and Southeast Asian scripts; Georgian, Armenian and Ethiopic;
   Chinese, Japanese and Korean. Hebrew and Arabic have both designs. The regional forms of Han
   characters are not affected: the built-in font has the Japanese, Korean and Chinese ones.

   *Proposed:* C2 as it is, together with DejaVu Serif as a built-in font for Greek and Cyrillic, about
   20 KB for each face as WOFF2; `SERIF_FAMILIES` has its name already. For the other scripts, a
   document that wants a serif font names it. `features.md` promises already that "a document that
   names no font looks the same on every machine", which is not true of its fallback fonts.

   *Alternative:* a built-in font of another design comes after the installed fonts of the right one. This
   keeps the look of today, and gives up goal 1 and the saved scan for `serif` text in those scripts.

   Of the 61 HTML files in `gallery` and `tests/documents`, 56 have the same fonts with and without the
   installed ones, on a machine with 108 font files. Of the other five, `gallery/poster` and
   `gallery/typography` name installed fonts, and `multiscript.html` has Tibetan, which no built-in font
   has, and Latin punctuation in Noto Naskh Arabic (C1). C2 changes the Cyrillic of `gallery/scripts` and
   a `↦` in `gallery/report`.

2. **`@font-face` and engine names (S2).** Today a document can replace what `sans-serif` is by defining a
   family "TeX Gyre Heros". *Proposed:* no longer. The name behind the keyword is a detail of Umbruch, and
   `--font-dir` is the way to replace it.

3. **A built-in family that a document names (S1).** `font-family: "TeX Gyre Termes"` needs a scan, because
   an installed copy can have more. *Alternative:* the built-in family is enough. That saves the scan,
   and loses the installed weights of families such as Noto Sans Hebrew, of which two are built in.

4. **The query without fontconfig (C1, part 4).** Of what is released only the glibc Linux binary has it. In
   the others and in the Python package a character is missing if only a font that is in none of the
   tables has it, so goal 1 does not hold between those builds for such characters.
   *Proposed:* leave it and say so in `features.md`. The alternative is to read the `cmap` of the installed
   fonts in the order of S5. That works everywhere, but what it costs has not been measured, and the
   first font by path is not a good choice of design.

## Tests

The rules are written so that each can be a test, named after it, that needs no installed fonts of the
machine: a directory of small fonts made for the tests takes the place of the installed ones. This
needs a way to set that directory, which `--font-dir` is not, because supplied fonts are base fonts.
The scan table needs a way to see that `full` was not made.

Of the reftests in `tests/wpt/css/css-fonts`, `font-face-unicode-range-2` and `-nbsp` are listed as failing
and test F5. `first-available-font-001` passes, but says nothing yet: by the two rows for P2 both of its
boxes are measured with `sans-serif`. Goal 1 has a test of its own: the documents in `gallery` that
name no font are rendered with and without the installed fonts, and the results are the same.

## Order of work

1. The test directory for installed fonts, and tests for the rules that hold today.
2. The databases `base` and `full`: S1 to S5, G1, F1, F2 and V2. It replaces the separate database of #453.
3. C1 and C2, with DejaVu Serif for Greek and Cyrillic; C11. After this the scan of #176
   is left only in the cases of the table above.
4. The keywords: G2 to G5, M1, M2.
5. Conformance: C9, F6, E1.
6. P2. The cascade has to know the fonts of the document, and the cache of the ratios must not outlive
   them. The order of declarations is a bug of its own that can be fixed at once.
7. On their own, in any order: F5 (`unicode-range`), C8, C10.
