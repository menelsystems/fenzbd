//! RSS/Atom parsing with newznab attribute support.
//!
//! A deliberately small streaming parser (quick-xml) that extracts what sabnzbd takes from
//! `feedparser`: title, NZB link (enclosure or link), info URL, size, category, posting age and
//! season/episode. It accepts RSS 2.0, Atom, and the `newznab:attr` / `nZEDb` / `nntmux`
//! extension elements under any namespace prefix.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::DateTime;
use fenzbd_config::units::from_units;
use quick_xml::{Reader, XmlVersion};
use quick_xml::events::{BytesStart, Event};
use regex::Regex;

use crate::error::{Error, Result};

/// One normalised feed entry (before filters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedEntry {
    /// Release title.
    pub title: String,
    /// NZB URL (spaces quoted, always starts with `http`).
    pub link: String,
    /// Info page (the `guid`/`id` when it is a different URL).
    pub infourl: Option<String>,
    /// Indexer category text (`TV > HD`).
    pub category: Option<String>,
    /// Size in bytes, 0 when unknown.
    pub size: u64,
    /// Posting time (unix seconds), `usenetdate` preferred over the item date.
    pub age: Option<i64>,
    /// Season from newznab attributes (0 if absent).
    pub season: i64,
    /// Episode from newznab attributes (0 if absent).
    pub episode: i64,
}

#[derive(Default)]
struct Enclosure {
    href: String,
    length: Option<String>,
    mime: Option<String>,
}

#[derive(Default)]
struct Raw {
    title: Option<String>,
    link_text: Option<String>,
    atom_links: Vec<(String, String)>,
    enclosures: Vec<Enclosure>,
    id: Option<String>,
    description: Option<String>,
    summary: Option<String>,
    published: Option<String>,
    categories: Vec<String>,
    cattext: Option<String>,
    attrs: BTreeMap<String, String>,
}

static RE_SIZE1: LazyLock<Regex> = LazyLock::new(|| compile(r"(?i)Size:\s*(\d+\.\d+\s*[KMG]?)B\W*"));
static RE_SIZE2: LazyLock<Regex> = LazyLock::new(|| compile(r"(?i)\W*(\d+\.\d+\s*[KMG]?)B\W*"));
static RE_BR: LazyLock<Regex> = LazyLock::new(|| compile(r"(?i)<br\s*/?>"));
static RE_TAG: LazyLock<Regex> = LazyLock::new(|| compile(r"<[^>]+>"));
static RE_DIGITS: LazyLock<Regex> = LazyLock::new(|| compile(r"\d+"));

fn compile(p: &str) -> Regex {
    // The patterns are literals exercised by the unit tests.
    #[allow(clippy::expect_used)]
    Regex::new(p).expect("static regex")
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        let name = a.key.as_ref();
        (local(name) == key).then(|| {
            a.normalized_value(XmlVersion::Implicit1_0)
                .map_or_else(|_| String::new(), Cow::into_owned)
        })
    })
}

fn entity(name: &str) -> String {
    match name {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        _ => {
            let num = name.strip_prefix('#').and_then(|n| {
                n.strip_prefix(['x', 'X'])
                    .map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())
            });
            match num.and_then(char::from_u32) {
                Some(c) => c.to_string(),
                // Unknown (HTML) entities such as `&nbsp;` are kept verbatim.
                None => format!("&{name};"),
            }
        }
    }
}

fn decode(bytes: &[u8]) -> Cow<'_, str> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        // Undeclared legacy encodings are overwhelmingly latin-1.
        Err(_) => Cow::Owned(bytes.iter().map(|&b| char::from(b)).collect()),
    }
}

/// Parse a feed document into entries. Entries without a title or a usable `http` link are
/// dropped (sabnzbd logs "Empty RSS entry found").
///
/// # Errors
/// [`Error::Feed`] when the document is not well-formed XML or contains no feed at all.
pub fn parse_feed(bytes: &[u8]) -> Result<Vec<FeedEntry>> {
    parse_feed_counted(bytes).map(|(entries, _)| entries)
}

/// Like [`parse_feed`], also returning how many items the document held before invalid ones
/// were dropped (a feed whose items are all unusable is not an "empty feed").
///
/// # Errors
/// See [`parse_feed`].
pub fn parse_feed_counted(bytes: &[u8]) -> Result<(Vec<FeedEntry>, usize)> {
    let text = decode(bytes);
    let mut reader = Reader::from_str(&text);
    let mut p = Parser::default();
    loop {
        match reader
            .read_event()
            .map_err(|e| Error::Feed(e.to_string()))?
        {
            Event::Start(e) => p.open(&e),
            Event::Empty(e) => {
                p.open(&e);
                p.close();
            }
            Event::End(_) => p.close(),
            Event::Text(t) => p.text(&t),
            Event::CData(t) => p.text(&t),
            Event::GeneralRef(r) => p.text(&entity(&r)),
            Event::Eof => break,
            _ => {}
        }
    }
    if !p.saw_root {
        return Err(Error::Feed("no feed element found".into()));
    }
    Ok((p.out, p.raw_items))
}

#[derive(Default)]
struct Parser {
    path: Vec<String>,
    entry_depth: Option<usize>,
    cur: Raw,
    buf: String,
    out: Vec<FeedEntry>,
    saw_root: bool,
    raw_items: usize,
}

impl Parser {
    fn open(&mut self, e: &BytesStart<'_>) {
        let name = local(e.name().as_ref());
        if matches!(name.as_str(), "rss" | "feed" | "rdf") && self.path.is_empty() {
            self.saw_root = true;
        }
        self.path.push(name.clone());
        self.buf.clear();
        if self.entry_depth.is_none() {
            if matches!(name.as_str(), "item" | "entry") {
                self.entry_depth = Some(self.path.len());
                self.cur = Raw::default();
            }
            return;
        }
        match name.as_str() {
            "link" => {
                if let Some(href) = attr(e, "href") {
                    let rel = attr(e, "rel").unwrap_or_default();
                    if rel == "enclosure" {
                        self.cur.enclosures.push(Enclosure {
                            href,
                            length: attr(e, "length"),
                            mime: attr(e, "type"),
                        });
                    } else {
                        self.cur.atom_links.push((href, rel));
                    }
                }
            }
            "enclosure" => {
                if let Some(href) = attr(e, "url").or_else(|| attr(e, "href")) {
                    self.cur.enclosures.push(Enclosure {
                        href,
                        length: attr(e, "length"),
                        mime: attr(e, "type"),
                    });
                }
            }
            "category" => {
                if let Some(t) = attr(e, "term").or_else(|| attr(e, "label")) {
                    self.cur.categories.push(t);
                }
            }
            "attr" => {
                if let (Some(n), Some(v)) = (attr(e, "name"), attr(e, "value")) {
                    self.cur.attrs.insert(n, v);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, t: &str) {
        if self.entry_depth.is_some() {
            self.buf.push_str(t);
        }
    }

    fn close(&mut self) {
        let Some(depth) = self.entry_depth else {
            self.path.pop();
            return;
        };
        let name = self.path.last().cloned().unwrap_or_default();
        if self.path.len() == depth {
            // Closing the item itself.
            let raw = std::mem::take(&mut self.cur);
            self.entry_depth = None;
            self.raw_items += 1;
            if let Some(e) = normalise(raw) {
                self.out.push(e);
            }
        } else if self.path.len() == depth + 1 {
            let text = self.buf.trim().to_owned();
            let c = &mut self.cur;
            match name.as_str() {
                "title" => c.title = Some(text),
                "link" if !text.is_empty() => c.link_text = Some(text),
                "guid" | "id" if !text.is_empty() => c.id = Some(text),
                "description" if !text.is_empty() => c.description = Some(text),
                "summary" | "content" if !text.is_empty() => c.summary = Some(text),
                "pubdate" | "published" | "updated" | "date" if c.published.is_none() => {
                    c.published = Some(text);
                }
                "category" if !text.is_empty() => c.categories.push(text),
                "cattext" if !text.is_empty() => c.cattext = Some(text),
                _ => {}
            }
        }
        self.buf.clear();
        self.path.pop();
    }
}

/// Parse the date formats feeds use (RFC 2822, RFC 3339 and a few indexer variants).
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(d) = DateTime::parse_from_rfc2822(s) {
        return Some(d.timestamp());
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp());
    }
    for fmt in ["%Y-%m-%d %H:%M:%S %z", "%a, %d %b %Y %H:%M:%S %z"] {
        if let Ok(d) = DateTime::parse_from_str(s, fmt) {
            return Some(d.timestamp());
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(d) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return Some(d.and_utc().timestamp());
        }
    }
    None
}

fn first_number(s: Option<&String>) -> Option<i64> {
    RE_DIGITS.find(s?).and_then(|m| m.as_str().parse().ok())
}

fn normalise(r: Raw) -> Option<FeedEntry> {
    let title = r.title.clone().filter(|t| !t.is_empty())?;
    let mut link = String::new();
    let mut size = 0u64;

    if r.enclosures.is_empty() {
        link = r.link_text.clone().unwrap_or_default();
        if link.is_empty() {
            link = r
                .atom_links
                .iter()
                .find(|(_, rel)| rel.is_empty() || rel == "alternate")
                .or_else(|| r.atom_links.first())
                .map(|(h, _)| h.clone())
                .unwrap_or_default();
        }
        if link.is_empty() {
            // Items that only carry a permalink guid.
            if let Some(id) = r
                .id
                .as_ref()
                .filter(|i| i.to_lowercase().starts_with("http"))
            {
                link.clone_from(id);
            }
        }
    } else if let Some(enc) = r
        .enclosures
        .iter()
        .find(|e| e.mime.as_deref().is_none_or(|m| m == "application/x-nzb"))
    {
        // First enclosure whose type is absent or an NZB. A bad length keeps the link and
        // leaves the size unknown (sabnzbd's `except: pass`).
        link.clone_from(&enc.href);
        size = enc
            .length
            .as_deref()
            .and_then(|l| l.trim().parse().ok())
            .unwrap_or(0);
    }

    let infourl = r
        .id
        .as_ref()
        .filter(|i| **i != link && i.to_lowercase().starts_with("http"))
        .cloned();

    if size == 0 {
        size = r
            .attrs
            .get("size")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
    }
    if size == 0
        && let Some(desc) = r.description.as_ref().or(r.summary.as_ref())
    {
        let d = desc.replace('\n', " ").replace("&nbsp;", " ");
        if let Some(m) = RE_SIZE1.captures(&d).or_else(|| RE_SIZE2.captures(&d)) {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                size = from_units(&m[1]).max(0.0) as u64;
            }
        }
    }

    let age = r
        .attrs
        .get("usenetdate")
        .and_then(|d| parse_date(d))
        .or_else(|| r.published.as_deref().and_then(parse_date));

    // Season and episode only count when both are present, like sabnzbd's single `try`.
    let (season, episode) = match (
        first_number(r.attrs.get("season")),
        first_number(r.attrs.get("episode")),
    ) {
        (Some(s), Some(e)) => (s, e),
        _ => (0, 0),
    };

    let category = r
        .cattext
        .clone()
        .or_else(|| r.categories.first().cloned())
        .or_else(|| {
            let desc = r.description.as_ref().or(r.summary.as_ref())?;
            let head = RE_BR.split(desc).next().unwrap_or_default();
            Some(RE_TAG.replace_all(head, "").trim().to_owned())
        })
        .filter(|c| !c.is_empty());

    let link = link.trim().replace(' ', "%20");
    if link.is_empty() || !link.to_lowercase().starts_with("http") {
        tracing::info!("Empty RSS entry found ({link})");
        return None;
    }

    Some(FeedEntry {
        title,
        link,
        infourl,
        category,
        size,
        age,
        season,
        episode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rss(items: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
<channel><title>f</title><link>https://example.com/</link><description>d</description>
{items}</channel></rss>"#
        )
    }

    #[test]
    fn newznab_item() {
        let xml = rss(
            r#"<item>
<title>FakeShow.S04E03.720p.WEB.H264-Obfuscated</title>
<guid isPermaLink="true">https://example.com/download.php?guid=FakeKey</guid>
<link>https://cdn.example.com/cdn?t=get&amp;id=FakeKey&amp;apikey=FakeKey</link>
<pubDate>Tue, 20 May 2025 18:21:01 +0000</pubDate>
<category>TV &gt; HD</category>
<enclosure url="https://cdn.example.com/cdn?t=get&amp;id=FakeKey&amp;apikey=FakeKey" length="1209464000" type="application/x-nzb" />
<newznab:attr name="season" value="S04" />
<newznab:attr name="episode" value="E03" />
<newznab:attr name="usenetdate" value="Fri, 13 Apr 2018 05:46:25 +0000" />
</item>"#,
        );
        let e = parse_feed(xml.as_bytes()).unwrap();
        assert_eq!(e.len(), 1);
        let e = &e[0];
        assert_eq!(e.title, "FakeShow.S04E03.720p.WEB.H264-Obfuscated");
        assert_eq!(
            e.link,
            "https://cdn.example.com/cdn?t=get&id=FakeKey&apikey=FakeKey"
        );
        assert_eq!(
            e.infourl.as_deref(),
            Some("https://example.com/download.php?guid=FakeKey")
        );
        assert_eq!(e.category.as_deref(), Some("TV > HD"));
        assert_eq!((e.season, e.episode), (4, 3));
        assert_eq!(e.size, 1_209_464_000);
        // usenetdate wins over pubDate
        assert_eq!(e.age, Some(1_523_598_385));
    }

    #[test]
    fn nzedb_prefixes_and_cattext() {
        let xml = rss(
            r#"<item><title>Movie.2018</title><link>https://example.com/getnzb/x.nzb&amp;i=1</link>
<guid>https://example.com/details/x</guid>
<nzedb:attr name="season" value="2018"/><nntmux:attr name="episode" value="720"/>
<cattext>Movies &gt; HD</cattext><category>other</category></item>"#,
        );
        let e = &parse_feed(xml.as_bytes()).unwrap()[0];
        assert_eq!((e.season, e.episode), (2018, 720));
        assert_eq!(e.category.as_deref(), Some("Movies > HD"));
    }

    #[test]
    fn plain_link_and_size_from_description() {
        let xml = rss(
            r"<item><title>T</title><link>http://LINK</link><guid>http://LINK</guid>
<description><![CDATA[Some text<br/>Size: 1.5 GB<br>more]]></description></item>",
        );
        let e = &parse_feed(xml.as_bytes()).unwrap()[0];
        assert_eq!(e.link, "http://LINK");
        assert_eq!(e.infourl, None, "guid equal to link is not an info URL");
        assert_eq!(e.size, 1_610_612_736);
        assert_eq!(e.category.as_deref(), Some("Some text"));
    }

    #[test]
    fn size_without_label() {
        let xml = rss(
            r"<item><title>T</title><link>http://L</link>
<description>nice 12.5 MB release</description></item>",
        );
        assert_eq!(parse_feed(xml.as_bytes()).unwrap()[0].size, 13_107_200);
    }

    #[test]
    fn enclosure_must_be_nzb() {
        let xml = rss(
            r#"<item><title>T</title><link>http://LINK</link>
<enclosure url="http://img/x.jpg" length="10" type="image/jpeg"/></item>"#,
        );
        assert!(parse_feed(xml.as_bytes()).unwrap().is_empty());

        let xml = rss(
            r#"<item><title>T</title><link>http://LINK</link>
<enclosure url="http://img/x.jpg" length="10" type="image/jpeg"/>
<enclosure url="http://NZB_LINK" length="200" type="application/x-nzb"/></item>"#,
        );
        let e = &parse_feed(xml.as_bytes()).unwrap()[0];
        assert_eq!((e.link.as_str(), e.size), ("http://NZB_LINK", 200));
    }

    #[test]
    fn bad_enclosure_length_keeps_link() {
        let xml = rss(r#"<item><title>T</title><enclosure url="http://L" length="abc"/></item>"#);
        let e = &parse_feed(xml.as_bytes()).unwrap()[0];
        assert_eq!((e.link.as_str(), e.size), ("http://L", 0));
    }

    #[test]
    fn spaces_quoted_and_non_http_dropped() {
        let xml = rss(
            r"<item><title>A</title><link>http://x/a b.nzb</link></item>
<item><title>B</title><link>ftp://x/b.nzb</link></item>
<item><title>C</title></item>",
        );
        let e = parse_feed(xml.as_bytes()).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].link, "http://x/a%20b.nzb");
    }

    #[test]
    fn atom() {
        let xml = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>x</title>
<entry><title>Atom.Release</title><id>https://example.com/id/1</id>
<link rel="alternate" href="https://example.com/nzb/1"/>
<link rel="enclosure" href="https://example.com/dl/1.nzb" length="42" type="application/x-nzb"/>
<updated>2024-01-02T03:04:05Z</updated><category term="Movies"/></entry></feed>"#;
        let e = &parse_feed(xml.as_bytes()).unwrap()[0];
        assert_eq!(e.link, "https://example.com/dl/1.nzb");
        assert_eq!(e.size, 42);
        assert_eq!(e.category.as_deref(), Some("Movies"));
        assert_eq!(e.age, Some(1_704_164_645));
        assert_eq!(e.infourl.as_deref(), Some("https://example.com/id/1"));
    }

    #[test]
    fn invalid_documents() {
        assert!(parse_feed(b"<html><body>Login</body></html>").is_err());
        assert!(parse_feed(b"not xml at all <<<").is_err());
        assert!(
            parse_feed(rss("").as_bytes()).unwrap().is_empty(),
            "valid empty feed"
        );
    }

    #[test]
    fn html_entities_and_latin1() {
        let xml = rss("<item><title>Caf\u{e9}&nbsp;x &amp; y</title><link>http://l</link></item>");
        let e = &parse_feed(xml.as_bytes()).unwrap()[0];
        assert_eq!(e.title, "Caf\u{e9}&nbsp;x & y");
        let mut latin =
            rss("<item><title>Caf\u{e9}</title><link>http://l</link></item>").into_bytes();
        let pos = latin.windows(2).position(|w| w == [0xc3, 0xa9]).unwrap();
        latin.splice(pos..pos + 2, [0xe9]);
        assert_eq!(parse_feed(&latin).unwrap()[0].title, "Caf\u{e9}");
    }

    #[test]
    fn dates() {
        assert_eq!(
            parse_date("Tue, 20 May 2025 18:21:01 +0000"),
            Some(1_747_765_261)
        );
        assert_eq!(parse_date("2025-05-20T18:21:01Z"), Some(1_747_765_261));
        assert_eq!(parse_date("garbage"), None);
    }
}
