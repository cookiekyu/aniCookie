//! Search on nyaa.si through its RSS feed.

use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

const SITE: &str = "https://nyaa.si/";
const MIN_GAP: Duration = Duration::from_millis(1000);
const MAX_BODY: u64 = 32 * 1024 * 1024;

pub const ANIME: &str = "1_0";
pub const ENGLISH_ANIME: &str = "1_2";

pub const CATEGORIES: &[(&str, &str)] = &[
    ("0_0", "All categories"),
    ("1_0", "Anime"),
    ("1_1", "Anime - Music video"),
    ("1_2", "Anime - English-translated"),
    ("1_3", "Anime - Non-English-translated"),
    ("1_4", "Anime - Raw"),
    ("2_0", "Audio"),
    ("2_1", "Audio - Lossless"),
    ("2_2", "Audio - Lossy"),
    ("3_0", "Literature"),
    ("3_1", "Literature - English-translated"),
    ("3_2", "Literature - Non-English-translated"),
    ("3_3", "Literature - Raw"),
    ("4_0", "Live action"),
    ("4_1", "Live action - English-translated"),
    ("4_2", "Live action - Idol/Promotional video"),
    ("4_3", "Live action - Non-English-translated"),
    ("4_4", "Live action - Raw"),
    ("5_0", "Pictures"),
    ("5_1", "Pictures - Graphics"),
    ("5_2", "Pictures - Photos"),
    ("6_0", "Software"),
    ("6_1", "Software - Applications"),
    ("6_2", "Software - Games"),
];

pub const FILTERS: &[(&str, &str)] = &[("0", "No filter"), ("1", "No remakes"), ("2", "Trusted only")];

/// The same search on the website.
pub fn page_url(query: &str, category: &str, filter: &str) -> String {
    let mut text = String::new();
    for b in query.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => text.push(b.into()),
            _ => text += &format!("%{b:02X}"),
        }
    }
    format!("{SITE}?f={filter}&c={category}&q={text}")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    pub title: String,
    pub torrent_url: String,
    pub page_url: String,
    pub info_hash: String,
    pub category: String,
    pub size_text: String,
    pub size: u64,
    /// `YYYY-MM-DD HH:MM` in UTC, so it also sorts correctly as text.
    pub date: String,
    pub seeders: u32,
    pub leechers: u32,
    pub trusted: bool,
    pub remake: bool,
}

impl Release {
    /// `date` in seconds since 1970; 0 if it is unreadable.
    pub fn time(&self) -> u64 {
        let numbers: Vec<u64> = self.date.split(['-', ' ', ':']).filter_map(|n| n.parse().ok()).collect();
        let [year, month @ 1..=12, day, hour, minute] = numbers[..] else { return 0 };
        // Counted from March, so the leap day comes last.
        let (y, m) = if month > 2 { (year, month - 3) } else { (year.saturating_sub(1), month + 9) };
        let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day;
        days.saturating_sub(719_469) * 86400 + hour * 3600 + minute * 60
    }
}

pub struct Client {
    agent: ureq::Agent,
    last: Mutex<Option<Instant>>,
}

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent("anicookie/0.1")
            .build();
        Self { agent: config.into(), last: Mutex::new(None) }
    }

    /// The newest 75 matches. That is the feed's limit: it ignores sorting and paging.
    pub fn search(&self, query: &str, category: &str, filter: &str) -> Result<Vec<Release>> {
        let request = self
            .agent
            .get(SITE)
            .query("page", "rss")
            .query("q", query)
            .query("c", category)
            .query("f", filter);
        parse_feed(&String::from_utf8_lossy(&self.fetch(request)?))
    }

    pub fn torrent_file(&self, release: &Release) -> Result<Vec<u8>> {
        if !release.torrent_url.starts_with(SITE) {
            bail!("Unexpected download address: {}", release.torrent_url);
        }
        self.fetch(self.agent.get(&release.torrent_url))
    }

    fn fetch(&self, request: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> Result<Vec<u8>> {
        {
            // Holding the lock while sleeping keeps parallel requests spaced out too.
            let mut last = self.last.lock().unwrap();
            if let Some(wait) = last.and_then(|t| MIN_GAP.checked_sub(t.elapsed())) {
                std::thread::sleep(wait);
            }
            *last = Some(Instant::now());
        }
        let mut response = match request.call() {
            Ok(r) => r,
            Err(ureq::Error::StatusCode(429)) => bail!("Nyaa is limiting requests. Wait a minute and try again."),
            Err(ureq::Error::StatusCode(code)) => bail!("Nyaa answered with error {code}"),
            Err(e) => return Err(e).context("Could not reach nyaa.si"),
        };
        let mut body = Vec::new();
        response.body_mut().as_reader().take(MAX_BODY).read_to_end(&mut body)?;
        Ok(body)
    }
}

pub fn parse_feed(xml: &str) -> Result<Vec<Release>> {
    let mut reader = Reader::from_str(xml);
    let mut releases = Vec::new();
    let mut current: Option<Release> = None;
    let mut text = String::new();
    let mut saw_rss = false;
    loop {
        match reader.read_event().context("Nyaa sent a feed that could not be read")? {
            Event::Start(e) => {
                match e.name().as_ref() {
                    "rss" => saw_rss = true,
                    "item" => current = Some(Release::default()),
                    _ => {}
                }
                text.clear();
            }
            Event::Text(e) => text.push_str(&e.xml10_content()),
            Event::CData(e) => text.push_str(&e.xml10_content()),
            Event::GeneralRef(e) => {
                let entity = format!("&{};", e.xml10_content());
                text.push_str(&unescape(&entity).unwrap_or(std::borrow::Cow::Borrowed(&entity)));
            }
            Event::End(e) => {
                if e.name().as_ref() == "item" {
                    releases.extend(current.take());
                } else if let Some(r) = &mut current {
                    let value = text.trim();
                    match e.name().as_ref() {
                        "title" => r.title = value.into(),
                        "link" => r.torrent_url = value.into(),
                        "guid" => r.page_url = value.into(),
                        "pubDate" => r.date = parse_date(value),
                        "nyaa:seeders" => r.seeders = value.parse().unwrap_or(0),
                        "nyaa:leechers" => r.leechers = value.parse().unwrap_or(0),
                        "nyaa:infoHash" => r.info_hash = value.to_lowercase(),
                        "nyaa:category" => r.category = value.into(),
                        "nyaa:size" => {
                            r.size_text = value.into();
                            r.size = parse_size(value);
                        }
                        "nyaa:trusted" => r.trusted = value == "Yes",
                        "nyaa:remake" => r.remake = value == "Yes",
                        _ => {}
                    }
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_rss {
        bail!("Nyaa did not send a search feed. The site may be down or blocked on this connection.");
    }
    Ok(releases)
}

fn parse_size(text: &str) -> u64 {
    let mut parts = text.split_whitespace();
    let number: f64 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0.0);
    let power = match parts.next().unwrap_or("") {
        "KiB" => 1,
        "MiB" => 2,
        "GiB" => 3,
        "TiB" => 4,
        _ => 0,
    };
    (number * 1024f64.powi(power)) as u64
}

/// `Tue, 03 Nov 2009 07:03:00 -0000` to `2009-11-03 07:03`.
fn parse_date(text: &str) -> String {
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [_, day, month, year, time, ..] = parts[..] else { return text.into() };
    match (MONTHS.find(month), time.get(..5)) {
        (Some(at), Some(time)) => format!("{year}-{:02}-{day:0>2} {time}", at / 3 + 1),
        _ => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_same_search() {
        assert_eq!(page_url("Demons' 100% é", "1_0", "0"), "https://nyaa.si/?f=0&c=1_0&q=Demons%27%20100%25%20%C3%A9");
    }

    const FEED: &str = r#"<rss xmlns:nyaa="https://nyaa.si/xmlns/nyaa" version="2.0"><channel>
        <title>Nyaa - &#34;x&#34;</title><link>https://nyaa.si/</link>
        <item><title>[Group] Tom &amp; Jerry &#39;01&#39; 日本語</title>
        <link>https://nyaa.si/download/96659.torrent</link>
        <guid isPermaLink="true">https://nyaa.si/view/96659</guid>
        <pubDate>Tue, 03 Nov 2009 07:03:00 -0000</pubDate>
        <nyaa:seeders>12</nyaa:seeders><nyaa:leechers>2</nyaa:leechers>
        <nyaa:infoHash>45008E48c8800b7d7643337b2e70a634e4c69f6a</nyaa:infoHash>
        <nyaa:category>Software - Applications</nyaa:category><nyaa:size>1.5 GiB</nyaa:size>
        <nyaa:trusted>Yes</nyaa:trusted><nyaa:remake>No</nyaa:remake>
        <description><![CDATA[<a href="x">y</a>]]></description></item></channel></rss>"#;

    #[test]
    fn reads_every_field() {
        let found = parse_feed(FEED).unwrap();
        assert_eq!(
            found,
            vec![Release {
                title: "[Group] Tom & Jerry '01' 日本語".into(),
                torrent_url: "https://nyaa.si/download/96659.torrent".into(),
                page_url: "https://nyaa.si/view/96659".into(),
                info_hash: "45008e48c8800b7d7643337b2e70a634e4c69f6a".into(),
                category: "Software - Applications".into(),
                size_text: "1.5 GiB".into(),
                size: 1_610_612_736,
                date: "2009-11-03 07:03".into(),
                seeders: 12,
                leechers: 2,
                trusted: true,
                remake: false,
            }]
        );
    }

    #[test]
    fn dates_become_seconds() {
        let at = |date: &str| Release { date: date.into(), ..Default::default() }.time();
        assert_eq!(at("1970-01-01 00:01"), 60);
        assert_eq!(at("2024-02-29 12:30"), 1_709_209_800);
        assert_eq!(at("2026-01-01 00:00"), 1_767_225_600);
        assert_eq!(at("soon"), 0);
    }

    #[test]
    fn empty_feed_is_not_an_error_but_a_web_page_is() {
        assert!(parse_feed("<rss><channel></channel></rss>").unwrap().is_empty());
        assert!(parse_feed("<html><body>blocked</body></html>").is_err());
    }

    #[test]
    fn refuses_downloads_from_other_sites() {
        let r = Release { torrent_url: "https://nyaa.si.example.com/1.torrent".into(), ..Default::default() };
        assert!(Client::new().torrent_file(&r).is_err());
    }

    /// Uses the real site: `cargo test -- --ignored`
    #[test]
    #[ignore = "needs the network"]
    fn live_search_and_torrent_file() {
        let client = Client::new();
        let found = client.search("ubuntu", "6_0", "0").unwrap();
        let first = found.first().expect("at least one result");
        assert_eq!(first.info_hash.len(), 40);
        assert!(client.torrent_file(first).unwrap().starts_with(b"d"));
    }
}
