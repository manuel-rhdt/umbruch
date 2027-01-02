# Font matching: specification

Status: draft, for discussion. The rules (S1, G1, ...) say how fonts are to be chosen. The code does
not follow all of them yet: "Where the code differs" lists every difference that is known, and
"Decisions to make" the rules that are proposals. When a rule and the code disagree and the
difference is not listed, one of them has a bug.

The base is [CSS Fonts 4](https://drafts.csswg.org/css-fonts-4/) §5 (editor's draft of 30 December
2026). This document does not repeat it. It says what CSS leaves to the user agent, which is most of
what happens once `font-family` runs out: which fonts exist, what the generic families are, and the
"installed font fallback procedure", whose result "can vary across user agents".

## Who uses it

The font lists are from a survey of 20 sources of HTML (see below). What the users expect is an assumption: no
user has been asked.

- **U1, the note writer** turns Markdown into a PDF with Pandoc. The document names no font for the text, and
  `Menlo, Monaco, Consolas, 'Lucida Console', monospace` for code. They want it to look good without
  thinking about fonts, and every character to be there, whatever the language.
- **U2, the scientist from LaTeX** wants the look of LaTeX, formulas that fit the text, and the same PDF for all
  authors and in CI. They use a style sheet such as LaTeX.css, which brings Latin Modern with `@font-face`, or
  name a font of their TeX distribution, which the system may not know.
- **U3, the notebook user** prints from Jupyter, Quarto or Sphinx. The list starts with `system-ui` for the text
  and with Menlo or Consolas for code. Nobody chose these fonts. They want it to look like the page in
  the browser, with columns in code that line up.
- **U4, the web developer** makes invoices and reports on a server, with Bootstrap or Tailwind or the web
  font of a brand. The container has no fonts, the laptop has many. They want both to give the same PDF, and
  to learn about a difference before the customer does.
- **U5, the designer** has licensed fonts, in files for `@font-face` or installed and named exactly (`"Neue Haas
  Grotesk Display Pro"`). They want that font, in that weight, or an error. Nothing may be replaced in
  silence.
- **U6, the book publisher** brings all fonts, for several scripts, and wants the same pages in five years.
- **U7, the office user** has a letter or a CV with Calibri, Arial or Times New Roman. They want the same line and
  page breaks, and do not notice a substitute with the same widths.
- **U8, the writer in another script** writes Chinese, Arabic or Hindi and names no font, or one of their
  system. They want the right forms for the language, and a serif font in `serif` text. Several of the
  contributions to Umbruch by others are about Chinese or vertical text.

| | wants | served by |
| --- | --- | --- |
| U1, U3, U7, U8 | every character, no questions | the default: installed fonts are a last resort (C2) |
| U4, U6 | the same everywhere | `--no-system-fonts`; without it, no installed font for what the built-in ones have (goal 1) |
| U2, U5 | exactly the font that is named | `@font-face` (S1); a report of every replacement (I5, decision 9) |

The same list can mean different things. `"Neue Haas Grotesk", sans-serif` is a choice, and
`Menlo, Consolas, monospace` a habit. Umbruch cannot tell them apart, so it treats both as a request and
reports what it did.

### The survey

The first list for the text and for code, in the current versions of: Bootstrap, Tailwind, GitHub Markdown,
modern-normalize, Bulma, Pico, Water.css, Sakura, Simple.css, Gutenberg, LaTeX.css, Tufte CSS, reveal.js, Foundation,
VitePress, Pandoc, nbconvert, Furo, Read the Docs and MkDocs Material. With the rules below, and the fonts
that macOS and Windows usually have:

| | web font | the same on macOS, on Windows and in a container | different |
| --- | --- | --- | --- |
| text (20) | 4 | 13 | 3 |
| code (17) | 0 | 6 | 11 |

- 12 of the lists for text begin with `system-ui` or `-apple-system`, or have nothing that is usually installed
  before it. G2 alone makes these the same everywhere. The thirteenth, Pandoc, names no font.
- Code is different: most lists begin with SF Mono, Menlo or Consolas. So the code of a Jupyter notebook is set in
  Menlo on macOS, in Consolas on Windows and in the built-in font in a container.
- Several lists have names after `sans-serif`: "Apple Color Emoji", "Segoe UI Symbol", "Noto Color Emoji". They
  are there for characters that the font before them lacks (decision 8).

## Goals

A document that cares about its fonts brings them with `@font-face`, or uses the built-in ones, which are
to cover ordinary documents. Installed fonts are a convenience for those to whom it does not matter that
another machine gives another result. Hence two goals, one for each:

1. **Without installed fonts, the same document gives the same fonts.** This is so if the document names no
   font that it does not bring, and the base fonts (see "Sources") have its characters. The result
   then depends on the document, on what the caller passes (`--font-dir`, `--no-system-fonts`) and on the
   version and the build of Umbruch, and no installed font is looked for.
2. **With installed fonts, the result is what one expects from a browser.** A family that a browser finds by
   its name is found, and gives the same face. A character that a browser can show is shown, in a font
   for its script and language. It need not be the same font (see "Installed fonts").

And for both:

3. **What CSS defines is done as CSS defines it.**
4. **The font of a text depends on the text alone**: not on the rest of the document, nor on the
   order in which it is laid out.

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

| Source | Contents | Known from the start |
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
- **S3, aliases.** Some families have a substitute with the same advance widths, which is used if there is
  no family of the name itself (S1). For Helvetica, Arial, Times, Times New Roman, Courier and Courier
  New it is the matching TeX Gyre family, as an engine name in the base fonts. For Calibri and Cambria it
  is Carlito and Caladea, as installed fonts.
- **S4, names** are compared without regard to case, by Unicode default caseless matching, and against
  all localized family names of a font (CSS Fonts 4 §5.1).
- **S5, order.** Whatever is taken "first" among installed fonts is first by path and then by index in the
  file, not in the order in which the file system lists a directory. Supplied fonts are in the order
  of the `--font-dir` options, and then the same.
- **S6, identity.** A face is identified by the content of its file, its index in the file and its instance,
  never by its name. The same content is embedded once, also if it comes from two places. Two versions
  of a font are two fonts and are both embedded.

By S1 a document name always looks at the installed fonts, also if there is a built-in family of
that name: the installed one can have more weights and characters, and the document asked for it.

## Generic families

- **G1.** `serif`, `sans-serif` and `monospace` are the engine names TeX Gyre Termes, TeX Gyre Heros and
  Source Code Pro in the base fonts. So they are never looked up among the installed fonts, are not
  redefined by an `@font-face` rule that has the name of one of these fonts, and can be replaced with
  `--font-dir`.
- **G2.** `system-ui`, `ui-sans-serif` and `ui-rounded` are `sans-serif`, `ui-serif` is `serif` and
  `ui-monospace` is `monospace`. `-apple-system` and `BlinkMacSystemFont`, the older names of
  `system-ui` on macOS, are `sans-serif` too. A browser takes the font of the desktop for these. But
  they come first in the lists of many style sheet frameworks, whose users did not choose them, and
  with the built-in font such a document has the same fonts everywhere.
- **G3.** `math` is the engine name STIX Two Math in the base fonts, like G1.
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
     families, and for monospace text TeX Gyre Cursor; the general families; `sans-serif` and `serif`; DejaVu Sans.
  3. **The tail in the installed fonts.** The families for the script, as in part 2. If the tables have
     none for the script, these are "Noto Serif" and "Noto Sans" with the Unicode name of the script,
     the one of the design first. General families are not asked here.
  4. **The query.** The installed font that the system finds for the first character that is left, in
     the weight, style and language of the description (I1). It is repeated for the next character
     that is left.
  5. **The general families** of part 2 in the installed fonts, if the system has no such query.

- **C2.** Parts 3 to 5 are reached only by clusters that no font of parts 1 and 2 renders. So a built-in
  font comes before an installed one of a better design. Text in a built-in font can thus get an installed
  font for a character that no built-in font has, because the alternative is an empty box (I5). They, S1, S3, F6,
  E1 and M1 are the only rules that look at the installed fonts.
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
  a generic family and not in parts 2 to 5. If none of them has it, it is missing (CSS Fonts 4 §5.4).
- **C10, one algorithm.** Text that has no runs of its own (hyphens, margin boxes) gets the fonts that it
  would get if it had them.
- **C11, only what is drawn.** Characters that are not drawn with a font cause no lookup: the `▪` and `◦`
  of list markers are drawn as shapes, and a text in which no word can be hyphenated needs no hyphen.
- **C12, limits.** A font has at most 32 fallback fonts for a description, and a document at most 256
  fonts. Beyond that a cluster is set in the primary font, with a warning.

Goal 4 holds up to C5: the font of a cluster can depend on the clusters next to it in its hole,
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
  comes `math` (G3).
- **M2.** The user agent style sheet says `math { font-family: math }`.

### SVG

- **V1.** SVG text follows the same rules, with the fonts of the document that the image is in. Its
  default family is `serif`.
- **V2.** An SVG image without text causes no lookup.

## Installed fonts

- **I1.** The installed fonts are only ever asked two things: the faces of a family (or the face with a
  PostScript or full name, F6), and a font for a character in a language. Both are questions that the
  system can answer without every font file being opened: fontconfig, Core Text and DirectWrite.
  Umbruch reads the files that it is given as an answer, and no others. Only where there is no such
  system library, all files are read once (a **scan**).
- **I2.** The system finds the files, and Umbruch chooses the face (F1). So the face is the same on every
  system that has the same files.
- **I3.** A substitute that the system offers for a family that it does not have is not taken, and the next
  family in the list is tried; S3 has the exceptions.
- **I4.** With `--no-system-fonts` both questions have no answer, and everything else stays the same.
- **I5.** If a character gets an installed font that the document does not name (C1, parts 3 to 5), there is a
  warning with the character and the font, once for each font: the result depends on the machine.
- **I6.** If a scan takes more than 100 ms, there is a warning with the time it took and the hint to use
  `--no-system-fonts`.

### How close this is to a browser

On Linux, Chromium takes the same font for a missing character whether the text is `serif` or `sans-serif`,
and mostly the one that fontconfig answers for the character and the language alone. Tried with the
Noto, Liberation, DejaVu, GNU FreeFont, WenQuanYi and IPA fonts installed (429 faces) and the standard
rules of fontconfig. Umbruch is the version of today, which takes an installed font before a built-in one:

| Text | Chromium | Umbruch |
| --- | --- | --- |
| `漢字`, `lang="ja"`, `serif` | WenQuanYi Zen Hei (without it IPA P Gothic) | Noto Serif CJK JP |
| `한국`, `lang="ko"`, `serif` | WenQuanYi Zen Hei (without it Noto Sans CJK KR) | Noto Serif CJK KR |
| Devanagari, `serif` | FreeSans | Noto Serif Devanagari |
| Georgian, `serif` | DejaVu Sans | Noto Serif Georgian |
| Mongolian | Noto Sans Mongolian | Unifont, by the query |
| Javanese | Noto Sans Javanese | Unifont, by the query |
| Coptic | Noto Sans Coptic | FreeSerif |

So for the scripts in the tables they are better than the browser, and come before the query. For the
others the query alone is worse than the browser, which is why part 3 makes the names of the Noto fonts
from the name of the script, and why the general families come last.

For names, Chromium on Linux asks fontconfig, which always answers with some font, and takes the answer only
if (`SkFontConfigInterface_direct.cpp` of Skia, and tried with other rules for fontconfig)

- the font has the family that was asked for, or the one that the configuration puts in its place, or
- a table in the source has both families in the same class: Arial, Arimo and Liberation Sans; Times New
  Roman, Tinos and Liberation Serif; Courier New, Cousine and Liberation Mono; Calibri and Carlito;
  Cambria and Caladea; and some Japanese and Chinese families.

Otherwise it goes on in the list. Nothing is measured, and TeX Gyre Heros is refused for Arial although
fontconfig offers it. Before it gives up, Blink tries Arial for Helvetica, Times New Roman for Times and
Courier New for Courier, and the other way round. S1 and S3 give the same with one table, in which the
TeX Gyre fonts take the place of the Liberation fonts.

The advance widths of TeX Gyre Heros, Termes and Cursor are those of Helvetica, Times and Courier in the AFM
files of Adobe for all of ASCII. Some others differ, among them `ø`, `ł`, `ı`, `¡`, `¿`, `ď` and `ť` in
Heros. The kerning is not the one of Adobe, nor is that of the Liberation fonts. The line height is another matter
(decision 1).

### When they are needed

This follows from the rules, and is what a test can check from the outside.

| The document has | Installed fonts |
| --- | --- |
| only generic families, and characters that the base fonts have | no |
| `@font-face` rules with `url()` sources, and uses those families | no |
| formulas, and names no font for them | no |
| SVG images whose text follows these rows, or that have none | no |
| a private use character in a generic family | no |
| `system-ui` or `-apple-system` first in the list, and characters that the base fonts have | no |
| a family name that it does not define, also if a built-in family or an alias has it | that family |
| `local()` | that face |
| a character that no base font has | the families for its script, then the query |

A family in the list is looked for when it is its turn: for the primary font, or for a cluster that no
font before it renders.

## Example

`<p lang="ja" style="font-family: Inter, serif">Größe ✓ 漢字</p>`, in a release build:

| Cluster | Chain | Font |
| --- | --- | --- |
| `Größe` | Inter is a document name (S1): looked for | Inter if installed, else TeX Gyre Termes |
| `✓` | Inter, Termes; part 2: DejaVu Sans | Inter if it has it, else DejaVu Sans |
| `漢字` | Inter, Termes; part 2: Noto Sans CJK JP | Noto Sans CJK JP, also if Noto Serif CJK JP is installed (C2) |

Without `Inter` in the list no installed font is looked for, and the result is the same on every machine.

## An implementation

Not part of the specification. There are two font databases per document, `base` and `full`. `base` has
the document, supplied and built-in faces. `full` is a clone of it to which the installed faces are
added when a rule asks for them (I1): those of one family or file at a time, or all by a scan. A
`fontdb::ID` stays valid in a clone, and faces that are added later get new ones (checked with
fontdb 0.24, also after faces were removed), so an ID of `base` means the same face in `full`.
Therefore nothing has to translate IDs, and an SVG image can
start with `base` and go on with `full`: `usvg` hands its database to the font selector as a
`&mut Arc<Database>`. The hook that shapes the text (`TextShaper`) does not get it yet, but needs it
for fallback fonts.

`fontdb::Database::query` takes the first of equal faces, and `base` comes first in `full`. The
order in S1 thus has to be made by F1 and F2, not by the order of insertion.

The questions of I1 are `FcFontList` with a family and `FcFontMatch` with a character (which `fallback.rs`
has) for fontconfig; a font descriptor with the family and `CTFontCreateForString` for Core Text;
`FindFamilyName` and `MapCharacters` for DirectWrite. What they save depends on the machine. For one family in
a new process on Linux, with copies of the same fonts and the files in the page cache:

| Font files | scan with `fontdb` | fontconfig (through `font-kit`) | fontconfig without its cache |
| --- | --- | --- | --- |
| 117 | 1.2 ms | 2.5 ms | 50 ms |
| 1170 | 10 ms | 5 ms | 459 ms |
| 3510 | 31 ms | 15 ms | 1393 ms |

On Linux this is hardly a reason by itself. macOS and Windows have not been measured. The crates `font-kit`
and `fontique` have parts of it: `font-kit` asks Core Text for a family, but has no fallback for macOS or
Linux. `fontique` has a fallback for all three, but reads all font files on macOS.

#453 has part of this (G1 without a scan) with a separate database for the generic families, whose IDs
do not mean anything elsewhere.

## Where the code differs

As of master at 4b2fbaf2, without what has been done since (G1 to G3, M1, M2 and I6). "Seen" means that
a test document showed it, in a build with `embedded-fonts`; the others are read from the code.

| Rule | Today | |
| --- | --- | --- |
| C1, C2 | The chain is one list, and every name in it is looked up among all fonts. So the first character that the primary font lacks needs the installed fonts, and they win. | Seen: `Привет` in `serif` is set in DejaVu Serif if that is installed and in DejaVu Sans if not; `漢字` in `serif` with `lang="ja"` in Noto Serif CJK JP or Noto Sans CJK JP |
| C1, S3 | In the tail the generic family comes after the general families. For serif text it is found before, because `SERIF_FAMILIES` has "Times New Roman" and the alias applies. | Seen: `Hello` in `font-family: "Noto Naskh Arabic"` is DejaVu Serif if that is installed, else TeX Gyre Termes. By C1 it is TeX Gyre Termes |
| C1 | The query comes after the general families on all systems, and there are no families made from the name of the script. | Seen: Mongolian and Javanese in Unifont, Coptic in FreeSerif, with the Noto fonts installed |
| I5 | It is logged at the level `info`, which is not shown by default. | Seen: Tibetan in `serif` is set in Unifont without a message |
| I1 | The first lookup reads all font files. There is no query on macOS and Windows, nor in the musl binary and the Python package. | Seen on Linux |
| S3 | Calibri and Cambria have no substitute. | Seen |
| S1 | An installed face comes before a supplied one that matches equally well. | Seen |
| S2 | Faces of the document are used for engine names other than the generic families. | Seen: an `@font-face` rule for `"DejaVu Sans"` sets the `✓` of `sans-serif` text |
| S3 | An alias is looked up among all fonts, so `Arial` is an installed TeX Gyre Heros. | Seen |
| S4 | Names are compared by their lowercase forms, which is not caseless matching (`ß` and `SS`). | |
| S5 | `fontdb` takes the first of equal faces in the order of `read_dir`. | Two copies of a font: the file system decides |
| G4 | `generic(...)` makes the whole declaration invalid. SVG text takes `cursive` and `fantasy` for `sans-serif`. | Seen: `cursive, monospace` is monospaced in HTML and sans-serif in SVG |
| G5 | SVG text takes a keyword in quotes (`"monospace"`, `"system-ui"`) for the keyword. | Seen |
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
| V2 | Every SVG image gets the database with the installed fonts. | |

`features.md` says that `embedded-fonts` is a default feature of the crate; `Cargo.toml` does not have
it in `default`.

## Decisions to make

The proposals follow from what each way of asking for a font can expect. `serif` asks for a good font of
that kind, and gets the choice of Umbruch, which has to be good and to stay the same. `Arial` in a list that
is often copied asks for something with the widths of Arial. The name of any other family asks for that
family.

1. **The line height of the built-in fonts.** In all twelve TeX Gyre faces `hhea` and the `usWin` fields are
   the bounding box of the font, and the `sTypo` fields add up to 1.2 em. They were set like this in 2007
   "following the recommendations" of a guide of that time (`qtm-hist.txt`), probably so that no program
   cuts off an accent; TeX does not use them. The fonts do not say which fields are meant
   (`USE_TYPO_METRICS`), so Umbruch and browsers take `hhea`. Then `line-height: normal` is

   | | regular | bold | `sTypo` | Liberation |
   | --- | --- | --- | --- | --- |
   | `sans-serif` | 1.43 | 1.43 | 1.20 | 1.15 |
   | `serif` | 1.34 | 1.46 | 1.20 | 1.15 |
   | Courier | 1.20 | 1.35 | 1.20 | 1.13 |

   (`monospace` is Source Code Pro now, and has 1.26 in all faces.)

   So a bold word makes a line of `serif` text higher than the lines around it. *Proposed:* the built-in TeX
   Gyre fonts use their `sTypo` fields. Then it is 1.2 for all of them, which is the line spacing that the
   makers of the fonts gave, and the upper end of what CSS 2 recommends (1.0 to 1.2). This changes the layout
   of every document that uses the built-in fonts and sets no `line-height`. *Alternative:* the metrics of
   the Liberation fonts, which is closer to a browser on Linux.

2. **Cyrillic and Greek for the built-in fonts.** The TeX Gyre fonts have no Cyrillic and no polytonic Greek.
   By C2 these are set in DejaVu Sans, also in `serif` text. *Proposed:* build in the Greek and Cyrillic of
   Tinos, Arimo and Cousine, 329 KB for all twelve faces as WOFF2 (SIL Open Font License). They fit in size
   and width:

   | | x-height | mean width of a to z |
   | --- | --- | --- |
   | TeX Gyre Termes | 0.450 | 0.459 |
   | Tinos | 0.459 | 0.459 |
   | DejaVu Serif | 0.519 | 0.570 |
   | TeX Gyre Heros | 0.524 | 0.489 |
   | Arimo | 0.528 | 0.490 |
   | DejaVu Sans | 0.547 | 0.563 |

   They do not replace the TeX Gyre fonts, because they have no small caps, old-style figures or fractions.
   Source Code Pro (decision 10) has both, and needs Cousine only for the Cyrillic of its italics. Symbols
   that TeX Gyre Termes lacks (`′`, `⇒`, `∈`, `↦`) can come from STIX Two Math, which is built in, before
   DejaVu Sans.

   For the other scripts whose built-in font is a sans-serif one (the Indic and Southeast Asian scripts,
   Georgian, Armenian and Ethiopic, Chinese, Japanese and Korean) a serif font costs more: the CJK font has
   3.7 MB for a weight. A document that wants one names it or brings it. Hebrew and Arabic have both designs.

3. **Builds without the Noto fonts.** Goal 1 is worth little if the built-in fonts do not have the
   characters. `cargo install umbruch` and the WebAssembly module have no Noto fonts, and the crate cannot
   contain them (a package may have 10 MB). There Chinese text, for one, needs the installed fonts.
   *Proposed:* say so where the installation is described. A crate for the fonts alone would be split by
   script to stay below the limit.

4. **`@font-face` and engine names (S2).** A document could replace what `sans-serif` is by defining a
   family "TeX Gyre Heros". It no longer can for the generic families. *Proposed:* the same for the other
   engine names. The name behind the keyword is a detail of Umbruch, and
   `--font-dir` is the way to replace it.

5. **A built-in family that a document names (S1).** By S1 `font-family: "TeX Gyre Termes"` looks for an
   installed copy, because it can have more. *Proposed:* change S1, so that the name of a built-in family is
   the built-in family, by goal 1. That loses the installed weights of families such as Noto Sans Hebrew, of
   which two are built in; `--font-dir` and `@font-face` with `local()` still reach them. It also means that
   two versions of a font are only embedded if the document brings one of them (S6). `Arial` and the other
   aliases are not names of built-in families: an installed Arial is used.

6. **More aliases (S3).** *Proposed:* only pairs with the same advance widths, checked by a test that compares the
   fonts, because then a substitute cannot change the line breaks by much. So Verdana, Georgia or Segoe UI have
   none, and the next family in the list is used.

7. **New Computer Modern Math.** The alternative to STIX Two Math is Latin Modern Math, which is built in, but
   lacks 843 mathematical characters that STIX Two Math has. New Computer Modern Math has all of them, all
   characters of Latin Modern Math, and the same `MATH` constants as far as compared. *Proposed:* it
   replaces Latin Modern Math, whose name becomes an alias. It is 320 KB larger. Script and blackboard
   capitals have other shapes. The text fonts of the family are not built in: about 340 KB for a face, and
   NewCM10-Regular is under the GPL with exceptions, unlike the math font (GUST Font License).

8. **A generic family as a composite (G1, C1).** In `system-ui, "Segoe UI", sans-serif, "Segoe UI Symbol"` a `✓`
   goes through the whole list before the built-in fonts of part 2 are asked, and gets an installed font on
   Windows. *Proposed:* a generic family is a composite of all built-in fonts in the order of part 2, as
   CSS Fonts 4 §2.1.5 allows. Then a character that a built-in font has never gets past the first generic
   family of a list, and goal 1 holds for U3 and U4. Names behind a generic family only get what no
   built-in font has, private use characters, and emoji (E1).

9. **How strict (U2, U5).** A family that does not exist is skipped without a message, as CSS says. For a designer
   this is a mistake that is found in print. *Proposed:* an option that makes it an error if the first
   family of a list does not exist, if an installed font is used that the document does not name, or if a
   character is missing. Without the option the first is a note, and the others are warnings.

10. **The built-in `monospace` font.** It is Source Code Pro now. Before, it was TeX Gyre Cursor, a Courier: thin, with
   serifs, and with a ligature for "fi" that is one column wide, so that code does not line up. The lists for
   code ask for Menlo, Consolas or Liberation Mono, which are all sturdier and without serifs. "Courier" and
   "Courier New" stay TeX Gyre Cursor. Compared were (size of four faces as WOFF2; the x-height of TeX
   Gyre Termes is 0.450, and that of TeX Gyre Heros 0.524):

   | | advance | x-height | box drawing | Greek, Cyrillic | size |
   | --- | --- | --- | --- | --- | --- |
   | TeX Gyre Cursor | 0.600 | 0.417 | 0 of 128 | Greek | |
   | Source Code Pro | 0.600 | 0.486 | 128 | both, but not in the italics | 276 KB |
   | Cousine, Liberation Mono | 0.600 | 0.528 | 40 | both | 277 KB |
   | IBM Plex Mono | 0.600 | 0.516 | 128 | Cyrillic | 101 KB |
   | DejaVu Sans Mono | 0.602 | 0.547 | 128 | both | 412 KB |
   | Hack | 0.602 | 0.547 | 128 | both | 254 KB |
   | JetBrains Mono | 0.600 | 0.550 | 128 | both | 236 KB |

   The ones with a large x-height look too big and too dark next to the built-in serif font at the same
   `font-size`, which is what `code` has without a style sheet. The advance width is that of the
   font before, so lines break in the same places. The italics get their Greek from TeX Gyre Cursor,
   which has the same width, and their Cyrillic from DejaVu Sans. The name "Source" is reserved by the
   license (SIL Open Font License), so the files are built in unmodified, with their hinting.

What C2 changes: of the 61 HTML files in `gallery` and `tests/documents`, 56 have the same fonts with and
without the installed ones, on a machine with 108 font files. Of the other five, `gallery/poster` and
`gallery/typography` name installed fonts, and `multiscript.html` has Tibetan, which no built-in font
has, and Latin punctuation in Noto Naskh Arabic (C1). C2 changes the Cyrillic of `gallery/scripts` and
a `↦` in `gallery/report`.

## Tests

The rules are written so that each can be a test, named after it, that needs no installed fonts of the
machine: a directory of small fonts made for the tests takes the place of the installed ones. This
needs a way to set that directory, which `--font-dir` is not, because supplied fonts are base fonts.
The table of when installed fonts are needed is tested by recording what I1 is asked.

Of the reftests in `tests/wpt/css/css-fonts`, `font-face-unicode-range-2` and `-nbsp` are listed as failing
and test F5. `first-available-font-001` passes, but says nothing yet: by the two rows for P2 both of its
boxes are measured with `sans-serif`. Goal 1 has a test of its own: the documents in `gallery` that
name no font are rendered with and without the installed fonts, and the results are the same.

## Order of work

1. The questions of I1 as an interface, with the scan behind it, and the test directory for installed fonts.
   Tests for the rules that hold today.
2. The databases `base` and `full`: S1 to S5, G1, F1, F2 and V2. It replaces the separate database of #453.
3. C1 and C2, with the fonts of decision 2; C11. After this a document that needs no installed
   fonts causes no scan (#176).
4. The keywords: G4 and G5. (G1 to G3, M1 and M2 are done.)
5. The system libraries behind I1, first Core Text, which also gives macOS its query. To be measured before
   and after on a machine where the scan is slow.
6. Conformance: C9, F6, E1.
7. P2. The cascade has to know the fonts of the document, and the cache of the ratios must not outlive
   them. The order of declarations is a bug of its own that can be fixed at once.
8. On their own, in any order: F5 (`unicode-range`), C8, C10.
