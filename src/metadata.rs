//! The metadata of the document: what the `<title>` and the `<meta>` elements say, for the XMP packet
//! of the PDF. The document information dictionary is derived from it by `lemon_pdf`.
//!
//! | `<meta name=...>`                                         | XMP |
//! | --------------------------------------------------------- | --- |
//! | (`<title>`), `dc.title`, `citation_title`                 | `dc:title` |
//! | `author`, `dc.creator`, `citation_author`                 | `dc:creator` |
//! | `description`, `dc.description`                           | `dc:description` |
//! | `keywords` (separated by commas) and `dc.subject`         | `dc:subject`, `pdf:Keywords` |
//! | (the `lang` of the root element) and `dc.language`        | `dc:language` |
//! | `date`, `dc.date`, `dcterms.issued`, `citation_publication_date`, `citation_date` | `dc:date` |
//! | `dc.publisher`, `citation_publisher`                      | `dc:publisher` |
//! | `dc.contributor`, `dc.rights`, `dc.source`, `dc.relation`, `dc.type` | the same property |
//! | `dc.identifier`, `citation_doi`                           | `dc:identifier`, more of them `xmp:Identifier` |
//! | `generator`                                               | `xmp:CreatorTool` |
//! | `citation_doi`, `citation_journal_title`, `citation_issn`, `citation_isbn`, `citation_volume`, `citation_issue`, `citation_firstpage`, `citation_lastpage` | `prism:doi` and so on (PRISM Basic Metadata 3.0) |
//!
//! Every `dc.` name can also be written with `dcterms.`. If a document has several of the names in a
//! row, the first one that has a value counts, with all of its values, because they are usually the
//! same thing for different readers. Only keywords and languages are collected from all of them. The
//! texts (title, description and rights) can have translations: `<meta>` elements with a `lang`.
//!
//! These dates are about the work and not about the file. The file itself is made now, or at the time that
//! `SOURCE_DATE_EPOCH` has (<https://reproducible-builds.org/specs/source-date-epoch/>). With the variable the
//! output does not depend on when it is made: the file identifier is derived from the content.

use lemon_pdf::metadata::{Date, DocumentMetadata, Identifier, LocalizedText, XmpSchema, XmpValue};

use crate::parser::ParsedData;
use crate::tagging::{attribute, collapse_whitespace, is_language_tag, text_content};
use crate::tree::{DomRef, TreeLinked};

struct Meta {
    /// In lower case, with `dc.` for `dcterms.`.
    name: String,
    content: String,
    lang: Option<String>,
}

/// The metadata of `dom`, whose root element has the language `lang`. Values that cannot be read are
/// left out with a warning.
pub fn from_dom(dom: &DomRef, lang: Option<&str>) -> DocumentMetadata {
    let mut metas = Metas::default();
    metas.collect(dom);

    let mut languages: Vec<String> = lang.map(str::to_owned).into_iter().collect();
    for language in metas.all("dc.language") {
        if !is_language_tag(language) {
            log::warn!("The language `{language}` of the metadata is not a language tag.");
        } else if !languages.iter().any(|other| other.eq_ignore_ascii_case(language)) {
            languages.push(language.to_owned());
        }
    }
    let mut keywords: Vec<String> = vec![];
    let split = metas.all("keywords").flat_map(|keywords| keywords.split(',')).map(str::trim);
    for keyword in split.chain(metas.all("dc.subject")) {
        if !keyword.is_empty() && !keywords.iter().any(|other| other == keyword) {
            keywords.push(keyword.to_owned());
        }
    }
    let doi = metas.first(&["citation_doi"]).and_then(|text| {
        let doi = bare_doi(&text);
        if doi.is_none() {
            log::warn!("The `citation_doi` `{text}` is not a DOI.");
        }
        doi
    });
    let mut identifiers = metas.values(&["dc.identifier"]).into_iter();
    let title = metas.title.take();
    DocumentMetadata {
        title: metas.localized(title, &["dc.title", "citation_title"]),
        description: metas.localized(None, &["description", "dc.description"]),
        rights: metas.localized(None, &["dc.rights"]),
        authors: metas.values(&["author", "dc.creator", "citation_author"]),
        contributors: metas.values(&["dc.contributor"]),
        publishers: metas.values(&["dc.publisher", "citation_publisher"]),
        keywords,
        languages,
        primary_identifier: identifiers.next().or_else(|| doi.as_ref().map(|doi| format!("doi:{doi}"))),
        identifiers: identifiers.map(Identifier::new).collect(),
        source: metas.first(&["dc.source"]),
        relations: metas.values(&["dc.relation"]),
        types: metas.values(&["dc.type"]),
        dates: metas.dates(&["date", "dc.date", "dc.issued", "citation_publication_date", "citation_date"]),
        creator_tool: metas.first(&["generator"]),
        extensions: metas.publication(doi).into_iter().collect(),
        ..Default::default()
    }
}

/// When the file is made: the time of the environment variable `SOURCE_DATE_EPOCH`, or that of the clock
/// if it is not set. There is no date if the variable is not a time, because whoever sets it does not want
/// the clock. (Ask once for a file, so that all of its dates are the same.)
pub fn build_date() -> Option<Date> {
    match std::env::var_os("SOURCE_DATE_EPOCH") {
        None => from_unix(crate::time::unix_seconds()?),
        Some(text) => {
            let date = text.to_str().and_then(|text| from_unix(text.trim().parse().ok()?));
            if date.is_none() {
                log::warn!("SOURCE_DATE_EPOCH is not a number of seconds since 1970, but {text:?}: the PDF gets no date.");
            }
            date
        }
    }
}

#[derive(Default)]
struct Metas {
    title: Option<String>,
    metas: Vec<Meta>,
}

impl Metas {
    /// Collects the elements of HTML that are not in the `<body>`.
    fn collect(&mut self, node: &DomRef) {
        if let ParsedData::Element(element) = &node.html_data {
            if element.name.ns != html5ever::ns!(html) {
                return;
            }
            match &*element.name.local {
                "body" => return,
                "title" if self.title.is_none() => {
                    let mut text = String::new();
                    text_content(node, &mut text);
                    self.title = Some(collapse_whitespace(&text)).filter(|text| !text.is_empty());
                }
                "meta" => {
                    let (Some(name), Some(content)) = (attribute(element, "name"), attribute(element, "content")) else {
                        return;
                    };
                    let mut name = name.trim().to_ascii_lowercase();
                    if let Some(term) = name.strip_prefix("dcterms.") {
                        name = format!("dc.{term}");
                    }
                    let content = collapse_whitespace(&content);
                    if !content.is_empty() {
                        let lang = attribute(element, "lang").map(|lang| lang.trim().to_owned());
                        let lang = lang.filter(|lang| is_language_tag(lang) && !lang.eq_ignore_ascii_case("x-default"));
                        self.metas.push(Meta { name, content, lang });
                    }
                }
                _ => {}
            }
        }
        for child in TreeLinked::children(node) {
            self.collect(&child);
        }
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.metas.iter().filter(move |meta| meta.name == name).map(|meta| meta.content.as_str())
    }

    /// The values of the first of the names that has any.
    fn values(&self, names: &[&str]) -> Vec<String> {
        let values = names.iter().map(|name| self.all(name).map(str::to_owned).collect::<Vec<_>>());
        values.into_iter().find(|values| !values.is_empty()).unwrap_or_default()
    }

    fn first(&self, names: &[&str]) -> Option<String> {
        self.values(names).into_iter().next()
    }

    /// The text and its translations. Without a `default`, it is the first text that has no language.
    fn localized(&self, default: Option<String>, names: &[&str]) -> LocalizedText {
        let mut text = LocalizedText { default, translations: vec![] };
        for meta in names.iter().flat_map(|name| self.metas.iter().filter(move |meta| meta.name == *name)) {
            match &meta.lang {
                None => {
                    text.default.get_or_insert_with(|| meta.content.clone());
                }
                Some(lang) if text.translations.iter().any(|(other, _)| other.eq_ignore_ascii_case(lang)) => {}
                Some(lang) => text.translations.push((lang.clone(), meta.content.clone())),
            }
        }
        text
    }

    /// The dates of the first of the names that has one that can be read.
    fn dates(&self, names: &[&str]) -> Vec<Date> {
        for name in names {
            let mut dates = vec![];
            for text in self.all(name) {
                match parse_date(text) {
                    Some(date) => dates.push(date),
                    None => log::warn!("The date `{text}` of the metadata cannot be read: it has to be like 2024-03-05."),
                }
            }
            if !dates.is_empty() {
                return dates;
            }
        }
        vec![]
    }

    /// Where an article was published, from the names that Google Scholar reads. The properties are the
    /// ones that publishers write into their PDF files.
    fn publication(&self, doi: Option<String>) -> Option<XmpSchema> {
        let journal = self.first(&["citation_journal_title"]);
        let mut schema =
            XmpSchema::new("http://prismstandard.org/namespaces/basic/3.0/", "prism", "PRISM Basic Metadata");
        for (name, value, description) in [
            ("doi", doi, "Digital Object Identifier of the article"),
            ("aggregationType", journal.as_ref().map(|_| "journal".to_owned()), "Type of the publication"),
            (
                "publicationName",
                journal.or_else(|| self.first(&["citation_conference_title", "citation_inbook_title"])),
                "Title of the publication that has the article",
            ),
            ("issn", self.first(&["citation_issn"]), "ISSN of the publication"),
            ("isbn", self.first(&["citation_isbn"]), "ISBN of the publication"),
            ("volume", self.first(&["citation_volume"]), "Volume of the publication"),
            ("number", self.first(&["citation_issue"]), "Issue in the volume"),
            ("startingPage", self.first(&["citation_firstpage"]), "First page of the article"),
            ("endingPage", self.first(&["citation_lastpage"]), "Last page of the article"),
        ] {
            if let Some(value) = value {
                schema = schema.with(name, XmpValue::Text(value), description);
            }
        }
        (!schema.properties.is_empty()).then_some(schema)
    }
}

/// The DOI without `doi:` or the address of the resolver.
fn bare_doi(text: &str) -> Option<String> {
    let starts = ["doi:", "https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/"];
    let start = starts.iter().find(|start| text.get(..start.len()).is_some_and(|text| text.eq_ignore_ascii_case(start)));
    let doi = text[start.map_or(0, |start| start.len())..].trim_start();
    let (prefix, suffix) = doi.split_once('/')?;
    (prefix.starts_with("10.") && !suffix.is_empty() && !doi.contains(' ')).then(|| doi.to_owned())
}

/// A date as HTML and XMP write it: a year, a month or a day, or a day and a time. HTML can have a
/// space before the time and no colon in the time zone, and Google Scholar has `2024/3/5`.
fn parse_date(text: &str) -> Option<Date> {
    let mut text = text.replacen(' ', "T", 1);
    if text.contains('/') {
        text = text.split('/').map(|field| format!("{field:0>2}")).collect::<Vec<_>>().join("-");
    }
    if let Some((_, zone)) = text.split_once('T').and_then(|(_, time)| time.split_once(['+', '-'])) {
        if zone.len() == 4 && zone.is_ascii() && !zone.contains(':') {
            text.insert(text.len() - 2, ':');
        }
    }
    text.parse().ok()
}

/// The date `seconds` after 1970-01-01, in UTC.
fn from_unix(seconds: u64) -> Option<Date> {
    // the civil date of a day count (H. Hinnant's algorithm)
    let days = (seconds / 86_400) as i64;
    let time = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (time / 3600, time % 3600 / 60, time % 60);
    // (a year of more than four digits is no date of XMP)
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> Option<String> {
        parse_date(text).map(|date| date.to_string())
    }

    #[test]
    fn dates_keep_their_precision() {
        for text in ["2024", "2024-03", "2024-02-29", "2024-03-05T14:30", "2024-03-05T14:30:07.5-08:00"] {
            assert_eq!(date(text).as_deref(), Some(text));
        }
        assert_eq!(date("2024-03-05 14:30+0530").as_deref(), Some("2024-03-05T14:30+05:30"));
        assert_eq!(date("2024/3/5").as_deref(), Some("2024-03-05"));
        assert_eq!(date("2024/12").as_deref(), Some("2024-12"));
        for text in ["2024-13-01", "2023-02-29", "2024-03-05T25:00", "2024-03-05T10", "yesterday", "24-03-05", "5/3/2024", "2024-03-05T10:00+é1"] {
            assert_eq!(date(text), None, "{text:?}");
        }
    }

    #[test]
    fn unix_time_is_converted() {
        let date = |seconds| from_unix(seconds).map(|date| date.to_string());
        assert_eq!(date(0).as_deref(), Some("1970-01-01T00:00:00Z"));
        assert_eq!(date(1_709_649_007).as_deref(), Some("2024-03-05T14:30:07Z"));
        assert_eq!(date(1_709_164_800).as_deref(), Some("2024-02-29T00:00:00Z"));
        assert_eq!(date(253_402_300_799).as_deref(), Some("9999-12-31T23:59:59Z"));
        assert_eq!(date(253_402_300_800), None);
        assert_eq!(date(u64::MAX), None);
    }

    #[test]
    fn dois_are_bare() {
        for text in ["10.1234/a/b", "doi:10.1234/a/b", "DOI: 10.1234/a/b", "https://doi.org/10.1234/a/b", "http://dx.doi.org/10.1234/a/b"] {
            assert_eq!(bare_doi(text).as_deref(), Some("10.1234/a/b"), "{text}");
        }
        for text in ["10.1234", "10.1234/", "https://example.com/10.1234/a", "tbd", "é/10.1"] {
            assert_eq!(bare_doi(text), None, "{text}");
        }
    }
}
