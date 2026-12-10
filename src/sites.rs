// The booru sites: the URL of a page of results and how each site's answer becomes slides.
// Ported from the browser extension's site managers (JavaScript). Realbooru (an HTML scraper) is left out.
use super::slide::{iso_date, id_text, MediaType, Slide};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Site {
    Danbooru,
    Derpibooru,
    E621,
    Gelbooru,
    Konachan,
    Rule34,
    Safebooru,
    Tantabus,
    Xbooru,
    Yandere,
    Hydrus,
    Local,
    // Beta (97): Philomena sites like Derpibooru.
    Furbooru,
    Manebooru,
    Ponybooru,
    // Beta (100): wallpapers.
    Wallhaven,
    // Beta (99): Rule34.paheal (Shimmie).
    Paheal,
    // Beta (101): an art site with an API, asked with a guest session.
    Inkbunny,
    /// Beta (98): a site added in the settings (`customSites`), by its place in that list.
    Custom(u8),
}

/// Beta (98): what a site added in the settings runs, which tells how it is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Danbooru,
    Moebooru,
    Gelbooru,
    Philomena,
    Shimmie,
}

/// Beta (98): the engines: (engine, its word in settings.json, its name).
pub const ENGINES: [(Engine, &str, &str); 5] = [
    (Engine::Danbooru, "danbooru", "Danbooru"),
    (Engine::Moebooru, "moebooru", "Moebooru"),
    (Engine::Gelbooru, "gelbooru", "Gelbooru 0.2"),
    (Engine::Philomena, "philomena", "Philomena"),
    (Engine::Shimmie, "shimmie", "Shimmie"),
];

#[derive(Clone, Copy)]
struct Custom {
    id: &'static str,
    name: &'static str,
    url: &'static str,
    engine: Engine,
}

static CUSTOM: std::sync::RwLock<Vec<Custom>> = std::sync::RwLock::new(Vec::new());

fn custom(n: u8) -> Option<Custom> {
    CUSTOM.read().unwrap_or_else(|e| e.into_inner()).get(n as usize).copied()
}

/// Beta (98): the sites added in the settings, read when MSG starts and when the list changes. Their strings are
/// kept as long as MSG runs (a few for each change), so a site's id, name and address are `&'static str` like the
/// built-in ones'. A site listed twice counts once.
pub fn set_custom(list: &[Value]) {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let mut sites: Vec<Custom> = Vec::new();
    for entry in list {
        let Some((url, key)) = entry["url"].as_str().and_then(custom_address) else { continue };
        let Some(engine) = ENGINES.iter().find(|e| Some(e.1) == entry["engine"].as_str()).map(|e| e.0) else { continue };
        let id = format!("custom:{key}");
        if sites.len() < 200 && !sites.iter().any(|s| s.id == id) {
            sites.push(Custom { id: leak(id), name: leak(key), url: leak(url), engine });
        }
    }
    *CUSTOM.write().unwrap_or_else(|e| e.into_inner()) = sites;
}

/// Beta (98): a site's address as MSG asks it (scheme, host, port and path, without the / at the end), and the host,
/// port and path as its key.
pub fn custom_address(text: &str) -> Option<(String, String)> {
    let url = crate::net::web_url(text.trim())?;
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let key = format!("{}{port}{}", url.host_str()?, url.path().trim_end_matches('/'));
    Some((format!("{}://{key}", url.scheme()), key))
}

impl Site {
    pub const ALL: [Site; 18] = [
        Site::Danbooru, Site::Derpibooru, Site::E621, Site::Furbooru, Site::Gelbooru, Site::Inkbunny, Site::Konachan, Site::Manebooru, Site::Ponybooru,
        Site::Rule34, Site::Paheal, Site::Safebooru, Site::Tantabus, Site::Wallhaven, Site::Xbooru, Site::Yandere, Site::Hydrus, Site::Local,
    ];

    /// All the sites: the built-in ones, then those added in the settings (beta 98), then Hydrus and your folders.
    pub fn all() -> Vec<Site> {
        let added = CUSTOM.read().unwrap_or_else(|e| e.into_inner()).len() as u8;
        let (sites, own) = Site::ALL.split_at(Site::ALL.len() - 2);
        sites.iter().copied().chain((0..added).map(Site::Custom)).chain(own.iter().copied()).collect()
    }

    /// How a site is asked: itself, or for a site added in the settings (beta 98) the built-in site of its engine
    /// that takes no account (so no key of another site goes to it).
    pub fn kind(self) -> Site {
        match self {
            Site::Custom(n) => match custom(n).map(|c| c.engine) {
                Some(Engine::Danbooru) | None => Site::Danbooru,
                Some(Engine::Moebooru) => Site::Konachan,
                Some(Engine::Gelbooru) => Site::Xbooru,
                Some(Engine::Philomena) => Site::Furbooru,
                Some(Engine::Shimmie) => Site::Paheal,
            },
            other => other,
        }
    }

    /// The Settings › Beta switch a site comes with: without it the site isn't listed or searched.
    pub fn beta(self) -> Option<&'static str> {
        match self {
            Site::Furbooru | Site::Manebooru | Site::Ponybooru => Some("betaPhilomena"),
            Site::Wallhaven => Some("betaWallhaven"),
            Site::Paheal => Some("betaPaheal"),
            Site::Inkbunny => Some("betaInkbunny"),
            Site::Custom(_) => Some("betaCustomSites"),
            _ => None,
        }
    }

    /// The id used in settings.json (sitesToSearch) and in saved favorites.
    pub fn id(self) -> &'static str {
        match self {
            Site::Danbooru => "DANB",
            Site::Derpibooru => "DERP",
            Site::E621 => "E621",
            Site::Gelbooru => "GELB",
            Site::Konachan => "KONA",
            Site::Rule34 => "RULE",
            Site::Safebooru => "SAFE",
            Site::Tantabus => "TANT",
            Site::Xbooru => "XBOO",
            Site::Yandere => "YAND",
            Site::Hydrus => "HYDR",
            Site::Local => "LOCL",
            Site::Furbooru => "FURB",
            Site::Manebooru => "MANE",
            Site::Ponybooru => "PONY",
            Site::Wallhaven => "WALL",
            Site::Paheal => "PAHE",
            Site::Inkbunny => "INKB",
            Site::Custom(n) => custom(n).map_or("", |c| c.id),
        }
    }

    pub fn from_id(id: &str) -> Option<Site> {
        Site::all().into_iter().find(|s| s.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Site::Danbooru => "Danbooru",
            Site::Derpibooru => "Derpibooru",
            Site::E621 => "e621",
            Site::Gelbooru => "Gelbooru",
            Site::Konachan => "Konachan",
            Site::Rule34 => "Rule34",
            Site::Safebooru => "Safebooru",
            Site::Tantabus => "Tantabus",
            Site::Xbooru => "Xbooru",
            Site::Yandere => "Yande.re",
            Site::Hydrus => "Hydrus",
            Site::Local => "Your folders",
            Site::Furbooru => "Furbooru",
            Site::Manebooru => "Manebooru",
            Site::Ponybooru => "Ponybooru",
            Site::Wallhaven => "Wallhaven",
            Site::Paheal => "Rule34.paheal",
            Site::Inkbunny => "Inkbunny",
            Site::Custom(n) => custom(n).map_or("", |c| c.name),
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            Site::Danbooru => "https://danbooru.donmai.us",
            Site::Derpibooru => "https://derpibooru.org",
            Site::E621 => "https://e621.net",
            Site::Gelbooru => "https://gelbooru.com",
            Site::Konachan => "https://konachan.com",
            Site::Rule34 => "https://rule34.xxx",
            Site::Safebooru => "https://safebooru.org",
            Site::Tantabus => "https://www.tantabus.ai",
            Site::Xbooru => "https://xbooru.com",
            Site::Yandere => "https://yande.re",
            Site::Furbooru => "https://furbooru.org",
            Site::Manebooru => "https://manebooru.art",
            Site::Ponybooru => "https://ponybooru.org",
            Site::Wallhaven => "https://wallhaven.cc",
            Site::Paheal => "https://rule34.paheal.net",
            Site::Inkbunny => "https://inkbunny.net",
            Site::Custom(n) => custom(n).map_or("", |c| c.url),
            // Hydrus's address is in the settings (hydrus::base).
            Site::Hydrus | Site::Local => "",
        }
    }

    pub fn page_limit(self) -> usize {
        match self.kind() {
            Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => 50,
            // Without an API key Wallhaven gives 24 a page, whatever is asked.
            Site::Wallhaven => 24,
            _ => 100,
        }
    }
}

/// The settings a search reads, taken from settings.json when the search starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub images: bool,
    pub gifs: bool,
    pub videos: bool,
    pub explicit: bool,
    pub questionable: bool,
    pub safe: bool,
    /// The tags that hide a post on their own.
    pub blacklist: HashSet<String>,
    /// Beta (65): the blacklist's other lines, read as e621 reads them.
    pub blacklist_rules: Vec<Rule>,
    pub derpibooru_key: String,
    pub tantabus_key: String,
    pub gelbooru_user: String,
    pub gelbooru_key: String,
    pub rule34_user: String,
    pub rule34_key: String,
}

impl Config {
    fn allows_media(&self, kind: MediaType) -> bool {
        match kind {
            MediaType::Image => self.images,
            MediaType::Gif => self.gifs,
            MediaType::Video => self.videos,
            MediaType::Unsupported => false,
        }
    }

    // With none of the three ticked nothing is filtered.
    fn allows_rating(&self, rating: &str) -> bool {
        if !self.explicit && !self.questionable && !self.safe {
            return true;
        }
        // Sites give "e" or "explicit"; Danbooru's and Gelbooru's "g"/"general" is safe.
        match rating.chars().next() {
            Some('e') => self.explicit,
            Some('q') => self.questionable,
            Some('s' | 'g') => self.safe,
            _ => false,
        }
    }

    /// A post of your own folders, which have only tags and a file.
    pub fn is_blacklisted(&self, tags: &str, file: &str) -> bool {
        self.hides(tags, None, file, None)
    }

    /// The blacklist: one of its tags, or a line (beta) all of which matches.
    fn hides(&self, tags: &str, rating: Option<&str>, file: &str, score: Option<i64>) -> bool {
        tags.split_whitespace().any(|t| self.blacklist.contains(t)) || self.blacklist_rules.iter().any(|r| r.matches(tags, rating, file, score))
    }

    pub fn accepts(&self, file_url: &str, rating: Option<&str>, tags: &str, score: Option<i64>) -> Option<MediaType> {
        let kind = MediaType::from_path(file_url);
        // Counted for the empty result's reason (Hidden): the first filter that stops the post.
        let reason = if !self.allows_media(kind) {
            2
        } else if !rating.is_none_or(|r| self.allows_rating(r)) {
            1
        } else if self.hides(tags, rating, file_url, score) {
            0
        } else {
            return Some(kind);
        };
        HIDDEN.with(|h| h.set({
            let mut n = h.get();
            n[reason] += 1;
            n
        }));
        None
    }
}

/// Beta (126): a rating safe to show anyone. Stricter than the filter's first letter: Gelbooru's "sensitive" isn't.
pub fn safe_rating(rating: &str) -> bool {
    matches!(rating, "s" | "safe" | "g" | "general")
}

/// Beta (65): a blacklist line as e621 reads it. It hides a post when all its plain terms match, none of its `-`
/// terms do, and one of its `~` terms does (when it has any).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    all: Vec<Term>,
    none: Vec<Term>,
    any: Vec<Term>,
}

#[derive(Clone, Debug, PartialEq)]
enum Term {
    Tag(String),
    /// rating:e (the first letter).
    Rating(char),
    /// type:webm (the file's ending).
    Type(String),
    /// score:<0, score:>=10, score:5 as the scores it covers, both ends in.
    Score(i64, i64),
}

impl Term {
    fn parse(word: &str) -> Option<Term> {
        let number = |n: &str| n.parse::<i64>().ok();
        Some(match word.split_once(':') {
            Some(("rating", r)) => Term::Rating(r.chars().next()?),
            Some(("type", t)) if !t.is_empty() => Term::Type(t.into()),
            Some(("score", s)) => {
                let (low, high) = if let Some(n) = s.strip_prefix("<=") {
                    (i64::MIN, number(n)?)
                } else if let Some(n) = s.strip_prefix(">=") {
                    (number(n)?, i64::MAX)
                } else if let Some(n) = s.strip_prefix('<') {
                    (i64::MIN, number(n)? - 1)
                } else if let Some(n) = s.strip_prefix('>') {
                    (number(n)? + 1, i64::MAX)
                } else {
                    (number(s)?, number(s)?)
                };
                Term::Score(low, high)
            }
            _ if !word.is_empty() => Term::Tag(word.into()),
            _ => return None,
        })
    }

    fn matches(&self, tags: &str, rating: Option<&str>, file: &str, score: Option<i64>) -> bool {
        match self {
            Term::Tag(tag) => tags.split_whitespace().any(|t| t.eq_ignore_ascii_case(tag)),
            Term::Rating(r) => rating.and_then(|x| x.chars().next()).is_some_and(|x| x.eq_ignore_ascii_case(r)),
            Term::Type(ext) => file.split(['?', '#']).next().unwrap_or("").rsplit('.').next().is_some_and(|e| e.eq_ignore_ascii_case(ext)),
            Term::Score(low, high) => score.is_some_and(|s| (*low..=*high).contains(&s)),
        }
    }
}

impl Rule {
    fn matches(&self, tags: &str, rating: Option<&str>, file: &str, score: Option<i64>) -> bool {
        let hit = |t: &Term| t.matches(tags, rating, file, score);
        self.all.iter().all(hit) && !self.none.iter().any(hit) && (self.any.is_empty() || self.any.iter().any(hit))
    }
}

/// The blacklist from its text: a tag a line on its own hides a post as before, and with `lines` (beta) any other
/// line is a rule of all its words. Without it every word is a tag of its own. A line of only `-` terms hides nothing.
pub fn blacklist(text: &str, lines: bool) -> (HashSet<String>, Vec<Rule>) {
    if !lines {
        return (text.split_whitespace().map(String::from).collect(), vec![]);
    }
    let (mut tags, mut rules) = (HashSet::new(), vec![]);
    for line in text.lines().map(str::to_lowercase) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let [word] = words[..] {
            if matches!(Term::parse(word), Some(Term::Tag(_))) && !word.starts_with(['-', '~']) {
                tags.insert(word.to_string());
                continue;
            }
        }
        let mut rule = Rule::default();
        for word in words {
            let (list, word) = match word.strip_prefix('-') {
                Some(w) => (&mut rule.none, w),
                None => match word.strip_prefix('~') {
                    Some(w) => (&mut rule.any, w),
                    None => (&mut rule.all, word),
                },
            };
            list.extend(Term::parse(word));
        }
        if !rule.all.is_empty() || !rule.any.is_empty() {
            rules.push(rule);
        }
    }
    (tags, rules)
}

thread_local! {
    /// What `Config::accepts` turned away on this thread: [blacklist, rating, media type]. Parsing is synchronous,
    /// so `parse` reads it around one page.
    static HIDDEN: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
}

/// How many posts the filters hid: [blacklist, rating, media type].
pub type Hidden = [usize; 3];

/// "hidden: 38 by the blacklist, 12 by rating": why a search that found posts shows none (empty when nothing was hidden).
pub fn hidden_reason(h: Hidden) -> String {
    let parts: Vec<String> = [(h[0], "the blacklist"), (h[1], "rating"), (h[2], "media type")].iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} by {what}")).collect();
    if parts.is_empty() { String::new() } else { format!("hidden: {}", parts.join(", ")) }
}

/// Reads and clears what `accepts` hid on this thread.
pub fn take_hidden() -> Hidden {
    HIDDEN.with(|h| h.replace([0; 3]))
}

/// One site's place in a search: how many pages are read and whether the results have run out.
#[derive(Clone, Debug)]
pub struct Cursor {
    pub site: Site,
    pub page: usize,
    pub exhausted: bool,
    pub pool: Option<Pool>,
    /// A reading list entry's own search words (none: the search's).
    pub query: Option<String>,
    /// Hydrus: all the file ids the search found, read a page at a time.
    pub ids: Option<Vec<u64>>,
    /// What the filters hid from this site so far (Hidden).
    pub hidden: Hidden,
}

#[derive(Clone, Debug)]
pub struct Pool {
    pub id: u64,
    pub name: String,
    pub post_ids: Vec<u64>,
}

impl Cursor {
    pub fn new(site: Site) -> Cursor {
        Cursor { site, page: 0, exhausted: false, pool: None, query: None, ids: None, hidden: [0; 3] }
    }
}

// The search words as each site wants them: the first match of each pattern is replaced, in this order.
const DANBOORU_TERMS: &[(&str, &str)] = &[
    ("sort:id", "order:id"), ("sort:id_asc", "order:id_asc"), ("sort:id_desc", "order:id_desc"),
    ("sort:score", "order:score"), ("sort:score_asc", "order:score_asc"), ("sort:score_desc", "order:score_desc"),
    ("sort:-upload", ""),
];
const PHILOMENA_TERMS: &[(&str, &str)] = &[
    ("sort:id", ""), ("sort:id_asc", ""), ("sort:id_desc", ""), ("sort:score", ""), ("sort:score_asc", ""), ("sort:score_desc", ""),
    ("order:id", ""), ("order:id_asc", ""), ("order:id_desc", ""), ("order:score", ""), ("order:score_asc", ""), ("order:score_desc", ""),
    (r"rating:s\S*", "safe"), (r"rating:q\S*", "questionable"), (r"rating:e\S*", "explicit"), ("sort:-upload", ""),
];
const GELBOORU_TERMS: &[(&str, &str)] = &[
    (r"rating:s\S*", "rating:safe"), (r"rating:q\S*", "rating:questionable"), (r"rating:e\S*", "rating:explicit"),
    ("order:score", "sort:score"), ("order:score_desc", "sort:score"), ("sort:score_desc", "sort:score"), ("sort:-upload", ""),
];
const RULE34_TERMS: &[(&str, &str)] = &[
    (r"rating:s\S*", "rating:safe"), (r"rating:q\S*", "rating:questionable"), (r"rating:e\S*", "rating:explicit"),
    ("order:id", "sort:id"), ("order:id_asc", "sort:id_asc"), ("order:id_desc", "sort:id_desc"),
    ("order:score", "sort:score"), ("order:score_asc", "sort:score_asc"), ("order:score_desc", "sort:score_desc"),
    ("sort:-upload", ""),
];
// Inkbunny's search is words only: the ratings are the session's, and it has no sorting of these.
const INKBUNNY_TERMS: &[(&str, &str)] = &[(r"rating:\S*", ""), (r"(?:sort|order):\S*", "")];
// Rule34.paheal has no ratings (a rating: word is a tag nothing has), and all of it counts as explicit.
const PAHEAL_TERMS: &[(&str, &str)] = &[
    (r"rating:e\S*", ""), ("sort:id", "order:id"), ("sort:id_asc", "order:id_asc"), ("sort:id_desc", "order:id_desc"),
    ("sort:score", "order:score"), ("sort:score_asc", "order:score_asc"), ("sort:score_desc", "order:score_desc"), ("sort:-upload", ""),
];

pub fn site_query(site: Site, text: &str) -> String {
    let terms = match site.kind() {
        Site::Danbooru | Site::E621 | Site::Konachan | Site::Yandere => DANBOORU_TERMS,
        Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => PHILOMENA_TERMS,
        Site::Gelbooru | Site::Xbooru => GELBOORU_TERMS,
        Site::Rule34 | Site::Safebooru => RULE34_TERMS,
        // Another Shimmie may have ratings.
        Site::Paheal if site == Site::Paheal => PAHEAL_TERMS,
        Site::Paheal => DANBOORU_TERMS,
        Site::Inkbunny => INKBUNNY_TERMS,
        Site::Hydrus | Site::Local | Site::Wallhaven | Site::Custom(_) => &[],
    };
    let mut query = hot_query(site, text.trim());
    for (pattern, replacement) in terms {
        let re = RegexBuilder::new(pattern).case_insensitive(true).build().expect("term pattern");
        query = re.replace(&query, *replacement).into_owned();
    }
    query.trim().to_string()
}

/// The sites that can search by age, so they can show the hottest posts (the others would give the best of all time).
pub fn hot_supported(site: Site) -> bool {
    matches!(site, Site::E621 | Site::Danbooru | Site::Konachan | Site::Yandere | Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru)
}

fn hot_days(period: &str) -> i64 {
    match period {
        "day" => 1,
        "week" => 7,
        "month" => 30,
        _ => 365,
    }
}

/// Beta (26): the whole days of the period `back` periods before the last one, first and last (a day back is
/// yesterday).
pub fn hot_span(today: chrono::NaiveDate, period: &str, back: i64) -> (chrono::NaiveDate, chrono::NaiveDate) {
    let days = hot_days(period);
    let last = today - chrono::Duration::days(back * days);
    (last - chrono::Duration::days(days - 1), last)
}

/// `hot:day|week|month|year` (the Hottest front page) as the site's own age filter; `hot:week-2` is two weeks
/// before the last one (beta), as dates.
fn hot_query(site: Site, text: &str) -> String {
    let re = Regex::new(r"(?i)\bhot:(day|week|month|year)(?:-(\d+))?\b").expect("hot pattern");
    re.replace(text, |c: &regex::Captures| {
        let period = c[1].to_lowercase();
        let days = hot_days(&period);
        let back = c.get(2).and_then(|b| b.as_str().parse::<i64>().ok()).filter(|b| *b > 0);
        if let Some((first, last)) = back.filter(|_| hot_supported(site)).map(|b| hot_span(chrono::Local::now().date_naive(), &period, b)) {
            return match site {
                Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => format!("created_at.gte:{first} created_at.lt:{}", last + chrono::Duration::days(1)),
                _ => format!("date:{first}..{last}"),
            };
        }
        match site {
            Site::E621 => format!("date:{period}"),
            Site::Danbooru => format!("age:<{}", match period.as_str() { "day" => "1d", "week" => "1w", "month" => "1mo", _ => "1y" }),
            Site::Konachan | Site::Yandere => format!("date:>={}", (chrono::Local::now() - chrono::Duration::days(days)).format("%Y-%m-%d")),
            Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => format!("created_at.gte:{days} days ago"),
            _ => String::new(),
        }
    })
    .into_owned()
}

// Philomena wants commas between the tags and spaces inside them, except in these fields.
fn philomena_query(query: &str) -> String {
    const KEEP: [&str; 7] = ["aspect_ratio", "comment_count", "created_at", "faved_by", "orig_sha512_hash", "sha512_hash", "source_url"];
    query
        .split_whitespace()
        .flat_map(|w| w.split(','))
        .map(|item| if KEEP.iter().any(|k| item.starts_with(k)) { item.to_string() } else { item.replace('_', " ") })
        .collect::<Vec<_>>()
        .join(",")
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

/// Where a site lists the tags starting with `word`. None: your folders have no tag list.
pub fn tag_suggestions_url(site: Site, word: &str) -> Option<String> {
    let (base, w) = (site.url(), enc(word));
    Some(match site.kind() {
        Site::E621 | Site::Danbooru => format!("{base}/tags.json?search%5Bname_matches%5D={w}*&search%5Border%5D=count&limit=10"),
        Site::Konachan | Site::Yandere => format!("{base}/tag.json?name={w}*&order=count&limit=10"),
        Site::Gelbooru => format!("{base}/index.php?page=autocomplete2&term={w}&type=tag_query&limit=10"),
        Site::Rule34 => format!("https://api.rule34.xxx/autocomplete.php?q={w}"),
        Site::Safebooru | Site::Xbooru => format!("{base}/autocomplete.php?q={w}"),
        Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => format!("{base}/api/v1/json/search/tags?q={w}*&per_page=10"),
        Site::Paheal => format!("{base}/api/internal/autocomplete?s={w}"),
        // Wallhaven has no tag list to ask; Inkbunny's search has no tags.
        Site::Hydrus | Site::Local | Site::Wallhaven | Site::Inkbunny | Site::Custom(_) => return None,
    })
}

/// (tag, how many posts have it) from any site's answer: the fields differ, the shape is a list of tags.
pub fn parse_tag_suggestions(body: &str) -> Vec<(String, u64)> {
    let Ok(value) = serde_json::from_str::<Value>(body) else { return vec![] };
    let list = value.as_array().or_else(|| value["tags"].as_array());
    if let (None, Some(names)) = (list, value.as_object()) {
        // Rule34.paheal: {"landscape": {"count": 2}}.
        return names.iter().filter_map(|(name, tag)| Some((name.replace(' ', "_"), tag["count"].as_u64()?))).collect();
    }
    list.into_iter().flatten().filter_map(|tag| {
        let name = tag["name"].as_str().or_else(|| tag["value"].as_str())?;
        let number = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
        // Some give the count only in the label: "landscape (9927)".
        let in_label = || tag["label"].as_str()?.rsplit_once('(')?.1.trim_end_matches(')').parse().ok();
        let count = number(&tag["post_count"]).or_else(|| number(&tag["count"])).or_else(|| number(&tag["images"])).or_else(in_label).unwrap_or(0);
        Some((name.replace(' ', "_"), count))
    }).collect()
}

/// An e621 pool search: "pool:123" or a pool link.
pub fn pool_id(search: &str) -> Option<u64> {
    let re = regex::Regex::new(r"(?i)^(?:pool:|https?://(?:www\.)?e621\.net/pools/)(\d+)(?:[/?#]\S*)?$").unwrap();
    re.captures(search.trim())?.get(1)?.as_str().parse().ok()
}

// e621's login goes as basic auth (net::get), not in the address.
pub fn pool_url(id: u64) -> String {
    format!("https://e621.net/pools/{id}.json")
}

/// The address of the next page of results, or None when there is nothing to ask a server (own folders).
pub fn request_url(c: &Config, cursor: &Cursor, search: &str) -> Option<String> {
    let site = cursor.site;
    let page = cursor.page + 1;
    let limit = site.page_limit();
    let base = site.url();
    let query = enc(&site_query(site, search));
    Some(match site.kind() {
        Site::E621 => {
            if let Some(pool) = &cursor.pool {
                let ids: Vec<String> = pool.post_ids.iter().skip(cursor.page * limit).take(limit).map(|i| i.to_string()).collect();
                format!("{base}/posts.json?tags=id:{}&limit={limit}", ids.join(","))
            } else {
                format!("{base}/posts.json?tags={query}&page={page}&limit={limit}")
            }
        }
        Site::Danbooru => format!("{base}/posts.json?tags={query}&page={page}&limit={limit}"),
        Site::Konachan | Site::Yandere => format!("{base}/post.json?tags={query}&page={page}&limit={limit}"),
        Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => {
            let key = match site {
                Site::Derpibooru => c.derpibooru_key.as_str(),
                Site::Tantabus => c.tantabus_key.as_str(),
                _ => "",
            };
            let key = if key.is_empty() { String::new() } else { format!("&key={}", enc(key)) };
            let q = enc(&philomena_query(&site_query(site, search)));
            format!("{base}/api/v1/json/search/images?q={q}&page={page}&per_page={limit}{key}")
        }
        Site::Gelbooru => {
            let auth = if !c.gelbooru_user.is_empty() && !c.gelbooru_key.is_empty() {
                format!("&user_id={}&api_key={}", enc(&c.gelbooru_user), enc(&c.gelbooru_key))
            } else {
                String::new()
            };
            format!("{base}/index.php?page=dapi&s=post&q=index&tags={query}&pid={}&limit={limit}{auth}", page - 1)
        }
        Site::Rule34 => {
            let auth = if !c.rule34_user.is_empty() && !c.rule34_key.is_empty() {
                format!("&user_id={}&api_key={}", enc(&c.rule34_user), enc(&c.rule34_key))
            } else {
                String::new()
            };
            format!("https://api.rule34.xxx/index.php?page=dapi&s=post&q=index{auth}&tags={query}&pid={}&limit={limit}", page - 1)
        }
        Site::Safebooru => format!("{base}/index.php?page=dapi&s=post&q=index&json=1&tags={query}&pid={}&limit={limit}", page - 1),
        Site::Xbooru => format!("{base}/index.php?page=dapi&s=post&q=index&tags={query}&pid={}&limit={limit}", page - 1),
        // Safe and sketchy (nsfw needs an API key); the rating filter takes what isn't wanted.
        Site::Wallhaven => format!("{base}/api/v1/search?q={query}&page={page}&purity=110&sorting=date_added&order=desc"),
        Site::Paheal => format!("{base}/api/danbooru/find_posts?tags={query}&page={page}&limit={limit}"),
        // Inkbunny needs its session first (session::fetch_page, inkbunny_url).
        Site::Hydrus | Site::Local | Site::Inkbunny | Site::Custom(_) => return None,
    })
}

/// Beta (101): a page of Inkbunny's search with the guest session `sid`: the words among the keywords, newest first.
pub fn inkbunny_url(sid: &str, search: &str, page: usize) -> String {
    let text = enc(&site_query(Site::Inkbunny, search));
    format!("{}/api_search.php?sid={}&text={text}&keywords=yes&title=no&description=no&submissions_per_page=100&page={page}", Site::Inkbunny.url(), enc(sid))
}

/// Beta (101): the error Inkbunny gives for a session it no longer knows.
pub const INKBUNNY_OLD_SESSION: &str = "the guest session ended";

/// The slides in one answer, and how many posts the answer held before filtering
/// (fewer than the page size means the results have run out).
pub fn parse(c: &Config, site: Site, body: &str) -> Result<(Vec<Slide>, usize), String> {
    // Only web addresses from a site: anything else would be read as a local file or handed to mpv.
    let web = |u: &str| crate::net::web_url(u).is_some();
    let (mut slides, n) = parse_posts(c, site, body)?;
    slides.retain(|s| web(&s.file_url) && [Some(&s.preview_file_url), s.sample_file_url.as_ref()].into_iter().flatten().all(|u| u.is_empty() || web(u)));
    Ok((slides, n))
}

fn parse_posts(c: &Config, site: Site, body: &str) -> Result<(Vec<Slide>, usize), String> {
    match site.kind() {
        Site::E621 => json_posts(body, None)
            .or_else(|_| json_posts(body, Some("posts")))
            .map(|p| (p.iter().filter_map(|v| e621(c, &e621_old_post(v.clone()))).collect(), p.len())),
        Site::Danbooru => json_posts(body, None).map(|p| (p.iter().filter_map(|v| danbooru(c, site, v)).collect(), p.len())),
        Site::Konachan | Site::Yandere => json_posts(body, None).map(|p| (p.iter().filter_map(|v| moebooru(c, site, v)).collect(), p.len())),
        Site::Derpibooru | Site::Tantabus | Site::Furbooru | Site::Manebooru | Site::Ponybooru => json_posts(body, Some("images")).map(|p| (p.iter().filter_map(|v| philomena(c, site, v)).collect(), p.len())),
        Site::Safebooru => safebooru(c, body),
        Site::Gelbooru | Site::Rule34 | Site::Xbooru => dapi(c, site, body),
        Site::Wallhaven => json_posts(body, Some("data")).map(|p| (p.iter().filter_map(|v| wallhaven(c, v)).collect(), p.len())),
        Site::Paheal => paheal(c, site, body),
        Site::Inkbunny if body.contains("\"error_code\":2") => Err(INKBUNNY_OLD_SESSION.into()),
        Site::Inkbunny => json_posts(body, Some("submissions")).map(|p| (p.iter().filter_map(|v| inkbunny(c, v)).collect(), p.len())),
        Site::Hydrus | Site::Local | Site::Custom(_) => Ok((vec![], 0)),
    }
}

/// Beta (101): an Inkbunny submission. Its rating is General, Mature or Adult (s, q, e); the search gives no
/// keywords, so the artist and the kind stand in for the tags (the blacklist sees only those), and no score or size.
/// Only pictures, gifs and videos: the kind comes from the mimetype (stories, music and Flash are left out).
fn inkbunny(c: &Config, post: &Value) -> Option<Slide> {
    let file = str_of(post, "file_url_full")?.to_string();
    if !str_of(post, "mimetype").is_some_and(|m| m.starts_with("image/") || m.starts_with("video/")) {
        return None;
    }
    let rating = match str_of(post, "rating_id") {
        Some("0") => "s",
        Some("1") => "q",
        _ => "e",
    };
    let artist = str_of(post, "username").unwrap_or("").to_lowercase();
    let kind = str_of(post, "type_name").unwrap_or("").to_lowercase().replace(' ', "_");
    let tags = format!("{artist} {kind}").trim().to_string();
    let media = c.accepts(&file, Some(rating), &tags, None)?;
    let id = str_of(post, "submission_id")?;
    // "2026-12-01 02:46:50.052711+00": UTC.
    let date = str_of(post, "create_datetime").and_then(|d| d.get(..19)).map(|d| iso_date(&format!("{d} +0000"))).unwrap_or_default();
    Some(Slide {
        explicit: rating == "e",
        safe: rating == "s",
        site_id: Site::Inkbunny.id().into(),
        viewable_website_post_url: format!("{}/s/{id}", Site::Inkbunny.url()),
        preview_file_url: str_of(post, "thumbnail_url_huge_noncustom").unwrap_or(&file).into(),
        sample_file_url: str_of(post, "file_url_screen").filter(|_| media != MediaType::Video).map(String::from),
        // The search tells only the preview's size: its shape is the picture's, for the mosaic.
        width: num_of(post, "thumb_huge_noncustom_x"),
        height: num_of(post, "thumb_huge_noncustom_y"),
        date,
        media_type: media,
        tags,
        file_url: file,
        id: Value::String(id.into()),
        ..Default::default()
    })
}

/// Beta (99): Rule34.paheal's Danbooru-like answer (XML attributes). It has no ratings, and the score it gives is
/// always 0, so every post counts as explicit and has no score. Its file addresses have no ending: the uploaded file's
/// name gives the media type, and the address carries the ending as its query (?png), which the server ignores and a
/// download's name takes (files::safe_file_name). The tags are lowercased, as on the other sites. Another Shimmie
/// (beta 98) gives no rating either, so its posts have none: the rating filter lets them through.
fn paheal(c: &Config, site: Site, body: &str) -> Result<(Vec<Slide>, usize), String> {
    let explicit = site == Site::Paheal;
    // Another Shimmie may give its addresses from its own root (/_images/…).
    let base = crate::net::web_url(site.url());
    let full = |u: &str| base.as_ref().and_then(|b| b.join(u).ok()).map(String::from);
    let body = xml_entities(body);
    let doc = roxmltree::Document::parse(&body).map_err(|_| "the answer was not XML".to_string())?;
    let posts: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("post")).collect();
    let slides = posts
        .iter()
        .filter_map(|p| {
            let field = |name: &str| p.attribute(name).map(str::trim).filter(|s| !s.is_empty());
            let number = |name: &str| field(name).and_then(|n| n.parse().ok()).unwrap_or(0);
            let ending = field("file_name")?.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| (1..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()))?;
            let tags = field("tags").unwrap_or("").to_lowercase();
            let kind = c.accepts(&format!("x.{ending}"), explicit.then_some("e"), &tags, None)?;
            let file = format!("{}?{ending}", full(field("file_url")?)?);
            let id = field("id")?;
            Some(Slide {
                explicit,
                site_id: site.id().into(),
                viewable_website_post_url: format!("{}/post/view/{id}", site.url()),
                preview_file_url: field("preview_url").and_then(full).unwrap_or_else(|| file.clone()),
                width: number("width"),
                height: number("height"),
                date: iso_date(&format!("{} +0000", field("date").unwrap_or(""))),
                media_type: kind,
                md5: field("md5").unwrap_or("").into(),
                tags,
                file_url: file,
                id: Value::String(id.into()),
                sources: web_sources(field("source")),
                ..Default::default()
            })
        })
        .collect();
    Ok((slides, posts.len()))
}

/// Shimmie writes the fields with HTML's named characters (t&iacute;tulo), which XML doesn't know: Latin-1's become
/// the letters, and any other is kept as its text.
fn xml_entities(body: &str) -> std::borrow::Cow<'_, str> {
    const LATIN1: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro \
        para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml \
        Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute \
        acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide \
        oslash ugrave uacute ucirc uuml yacute thorn yuml";
    let re = Regex::new(r"&([A-Za-z][A-Za-z0-9]*);").expect("entity pattern");
    re.replace_all(body, |c: &regex::Captures| match &c[1] {
        "amp" | "lt" | "gt" | "quot" | "apos" => c[0].to_string(),
        name => LATIN1.split_whitespace().position(|n| n == name).and_then(|i| char::from_u32(160 + i as u32)).map_or_else(|| format!("&amp;{name};"), String::from),
    })
}

/// Beta (100): a wallpaper. Its purity is the rating (sfw, sketchy, nsfw); the search doesn't give the tags, so the
/// category and purity stand in for them, and the favorites for the score.
fn wallhaven(c: &Config, post: &Value) -> Option<Slide> {
    let file = str_of(post, "path")?.to_string();
    let purity = str_of(post, "purity").unwrap_or("nsfw");
    let rating = match purity {
        "sfw" => "s",
        "sketchy" => "q",
        _ => "e",
    };
    let tags = [str_of(post, "category").unwrap_or(""), purity].join(" ").trim().to_string();
    let kind = c.accepts(&file, Some(rating), &tags, Some(num_of(post, "favorites")))?;
    Some(Slide {
        explicit: rating == "e",
        safe: rating == "s",
        site_id: Site::Wallhaven.id().into(),
        viewable_website_post_url: str_of(post, "url").unwrap_or("").into(),
        // "original" keeps the picture's shape (the others are cropped).
        preview_file_url: post["thumbs"]["original"].as_str().unwrap_or(&file).into(),
        width: num_of(post, "dimension_x"),
        height: num_of(post, "dimension_y"),
        date: iso_date(&format!("{} +0000", str_of(post, "created_at").unwrap_or(""))),
        score: num_of(post, "favorites"),
        media_type: kind,
        tags,
        file_url: file,
        id: post.get("id")?.clone(),
        sources: web_sources(str_of(post, "source")),
        ..Default::default()
    })
}

fn json_posts(body: &str, key: Option<&str>) -> Result<Vec<Value>, String> {
    let value: Value = serde_json::from_str(body).map_err(|_| "the answer was not JSON".to_string())?;
    let posts = match key {
        Some(k) => value.get(k).cloned(),
        None => Some(value.clone()),
    };
    match posts {
        Some(Value::Array(a)) => Ok(a),
        _ => Err(value.get("message").or_else(|| value.get("reason")).and_then(Value::as_str).unwrap_or("unexpected answer").to_string()),
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn num_of(v: &Value, key: &str) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

/// The artist's own pages among a post's sources: web addresses only (e621 marks a removed one with "-").
fn web_sources<'a>(list: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    list.into_iter().map(str::trim).filter(|s| super::net::web_url(s).is_some()).map(String::from).collect()
}

fn absolute(base: &str, url: &str) -> String {
    if url.starts_with("//") {
        format!("https:{url}")
    } else if url.starts_with("http") {
        url.to_string()
    } else {
        format!("{base}{url}")
    }
}

/// e621 changed posts.json on 18.11.2026: a bare list instead of {"posts": …}, "files" in place of "file",
/// "preview" and "sample", the score under "stats" and the tags as one list without categories.
/// This gives a new post the old fields, which the rest of MSG reads; an old post passes unchanged.
pub fn e621_old_post(mut post: Value) -> Value {
    if let Some(files) = post.get("files").cloned() {
        let (meta, original) = (&files["meta"], &files["original"]);
        post["file"] = serde_json::json!({"url": original["url"], "md5": meta["md5"], "ext": meta["ext"], "width": original["width"], "height": original["height"]});
        post["preview"] = serde_json::json!({"url": files["preview"]["jpg"]});
        // Without a sample of its own, "sample" holds the original, as the old "sample.url" did: the mosaic's
        // wide tiles need it, the preview is only about 256 px.
        post["sample"] = serde_json::json!({ "url": files["sample"]["jpg"] });
    }
    if let Some(score) = post.get("stats").map(|s| s["score"].clone()) {
        post["score"] = score;
    }
    post
}

/// posts.json in the old shape, {"posts": [old posts]}, whichever shape e621 sent.
pub fn e621_old_posts(answer: Value) -> Value {
    match answer {
        Value::Array(posts) => serde_json::json!({ "posts": posts.into_iter().map(e621_old_post).collect::<Vec<_>>() }),
        other => other,
    }
}

/// An e621 post's tags, space-separated. Since 18.11.2026 e621 sends them as one list, without the categories
/// (artist, species …) it used to group them in.
pub fn e621_tags(post: &Value) -> String {
    let all = &post["tags"];
    let lists: Vec<&Value> = all.as_object().map_or_else(|| vec![all], |g| g.values().collect());
    lists.into_iter().filter_map(Value::as_array).flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
}

fn e621(c: &Config, post: &Value) -> Option<Slide> {
    let file = post.get("file")?;
    let id = post.get("id")?.clone();
    let md5 = str_of(file, "md5").unwrap_or("").to_string();
    // Without a login a globally blacklisted post has no URL; it can be rebuilt from the md5.
    let url = match str_of(file, "url") {
        Some(u) => u.to_string(),
        None if md5.len() >= 4 && md5.is_ascii() && str_of(file, "ext").is_some() => {
            format!("https://static1.e621.net/data/{}/{}/{md5}.{}", &md5[..2], &md5[2..4], str_of(file, "ext")?)
        }
        None => return None,
    };
    let groups = post.get("tags")?.as_object().cloned();
    let tags = e621_tags(post);
    let score = post.get("score").map(|s| num_of(s, "total")).filter(|n| *n != 0).unwrap_or_else(|| num_of(post, "score"));
    let kind = c.accepts(&url, post.get("rating").and_then(Value::as_str), &tags, Some(score))?;
    Some(Slide {
        explicit: post.get("rating").and_then(Value::as_str).is_some_and(|r| r.starts_with('e')),
        safe: post.get("rating").and_then(Value::as_str).is_some_and(safe_rating),
        site_id: "E621".into(),
        preview_file_url: post.get("preview").and_then(|p| str_of(p, "url")).unwrap_or(&url).to_string(),
        sample_file_url: post.get("sample").and_then(|p| str_of(p, "url")).map(String::from),
        viewable_website_post_url: format!("https://e621.net/posts/{}", id_text(&id)),
        width: num_of(file, "width"),
        height: num_of(file, "height"),
        date: iso_date(str_of(post, "created_at").unwrap_or("")),
        score,
        media_type: kind,
        md5,
        tags,
        tag_groups: groups,
        file_url: url,
        id,
        pools: post.get("pools").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default(),
        parent: post["relationships"]["parent_id"].as_u64(),
        has_children: post["relationships"]["has_children"].as_bool().unwrap_or(false)
            || post["relationships"]["children"].as_array().is_some_and(|c| !c.is_empty()),
        sources: web_sources(post.get("sources").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)),
        deleted: post["flags"]["deleted"] == true,
        video_samples: ["480p", "720p"].map(|q| str_of(&post["files"]["video"]["samples"][q], "url").map(String::from)),
        description: str_of(post, "description").unwrap_or("").trim().into(),
    })
}

fn danbooru(c: &Config, site: Site, post: &Value) -> Option<Slide> {
    let base = site.url();
    let file = absolute(base, str_of(post, "file_url")?);
    let preview = absolute(base, str_of(post, "preview_file_url").unwrap_or(&file));
    let tags = str_of(post, "tag_string").unwrap_or("").to_string();
    let kind = c.accepts(&file, post.get("rating").and_then(Value::as_str), &tags, Some(num_of(post, "score")))?;
    let mut groups = Map::new();
    for category in ["artist", "copyright", "character", "general", "meta"] {
        let words = str_of(post, &format!("tag_string_{category}")).unwrap_or("").split(' ').filter(|w| !w.is_empty()).map(|w| Value::String(w.into())).collect();
        groups.insert(category.into(), Value::Array(words));
    }
    let id = post.get("id")?.clone();
    Some(Slide {
        explicit: post.get("rating").and_then(Value::as_str).is_some_and(|r| r.starts_with('e')),
        // Danbooru's "s" is sensitive, not safe.
        safe: post.get("rating").and_then(Value::as_str) == Some("g"),
        site_id: site.id().into(),
        viewable_website_post_url: format!("{base}/posts/{}", id_text(&id)),
        preview_file_url: preview,
        sample_file_url: str_of(post, "large_file_url").map(|u| absolute(base, u)),
        width: num_of(post, "image_width"),
        height: num_of(post, "image_height"),
        date: iso_date(str_of(post, "created_at").unwrap_or("")),
        score: num_of(post, "score"),
        media_type: kind,
        md5: str_of(post, "md5").unwrap_or("").into(),
        tags,
        tag_groups: Some(groups),
        file_url: file,
        id,
        parent: post["parent_id"].as_u64(),
        has_children: post["has_children"].as_bool().unwrap_or(false),
        sources: web_sources(str_of(post, "source")),
        ..Default::default()
    })
}

fn moebooru(c: &Config, site: Site, post: &Value) -> Option<Slide> {
    let file = str_of(post, "file_url")?.to_string();
    let tags = str_of(post, "tags").unwrap_or("").to_string();
    let kind = c.accepts(&file, post.get("rating").and_then(Value::as_str), &tags, Some(num_of(post, "score")))?;
    let id = post.get("id")?.clone();
    let created = post.get("created_at");
    let seconds = created.and_then(|v| v.get("s")).or(created).map(id_text).unwrap_or_default();
    Some(Slide {
        explicit: post.get("rating").and_then(Value::as_str).is_some_and(|r| r.starts_with('e')),
        safe: post.get("rating").and_then(Value::as_str).is_some_and(safe_rating),
        site_id: site.id().into(),
        viewable_website_post_url: format!("{}/post/show/{}", site.url(), id_text(&id)),
        preview_file_url: str_of(post, "preview_url").unwrap_or(&file).into(),
        width: num_of(post, "width"),
        height: num_of(post, "height"),
        date: iso_date(&seconds),
        score: num_of(post, "score"),
        media_type: kind,
        md5: str_of(post, "md5").unwrap_or("").into(),
        tags,
        file_url: file,
        id,
        sources: web_sources(str_of(post, "source")),
        ..Default::default()
    })
}

fn philomena(c: &Config, site: Site, post: &Value) -> Option<Slide> {
    let reps = post.get("representations")?;
    let full = str_of(reps, "full")?.to_string();
    let tag_list: Vec<&str> = post.get("tags")?.as_array()?.iter().filter_map(Value::as_str).collect();
    let tags = tag_list.iter().map(|t| t.replace(' ', "_")).collect::<Vec<_>>().join(" ");
    let has = |t: &str| tag_list.contains(&t);
    let rating = if has("explicit") { "e" } else if has("suggestive") || has("questionable") { "q" } else { "s" };
    let kind = c.accepts(&full, Some(rating), &tags, Some(num_of(post, "score")))?;
    let id = post.get("id")?.clone();
    Some(Slide {
        explicit: rating == "e",
        // The dark tags go with any rating.
        safe: has("safe") && !["semi-grimdark", "grimdark", "grotesque"].iter().any(|t| has(t)),
        site_id: site.id().into(),
        viewable_website_post_url: format!("{}/images/{}", site.url(), id_text(&id)),
        preview_file_url: str_of(reps, "thumb").unwrap_or(&full).into(),
        width: num_of(post, "width"),
        height: num_of(post, "height"),
        date: iso_date(str_of(post, "created_at").unwrap_or("")),
        score: num_of(post, "score"),
        media_type: kind,
        md5: str_of(post, "sha512_hash").unwrap_or("").into(),
        tags,
        file_url: full,
        id,
        sources: web_sources(post.get("source_urls").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).chain(str_of(post, "source_url"))),
        description: str_of(post, "description").unwrap_or("").trim().into(),
        ..Default::default()
    })
}

// Gelbooru writes each field as an element, the others as attributes.
fn dapi(c: &Config, site: Site, body: &str) -> Result<(Vec<Slide>, usize), String> {
    let doc = roxmltree::Document::parse(body).map_err(|_| "the answer was not XML".to_string())?;
    if let Some(e) = doc.descendants().find(|n| n.has_tag_name("error")) {
        let text = e.text().unwrap_or("").trim().trim_end_matches('.').to_string();
        return Err(match site {
            Site::Rule34 => format!("{text}. Add your Rule34 user ID and API key in Settings → Sites & accounts."),
            _ => text,
        });
    }
    let posts: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("post")).collect();
    let slides = posts
        .iter()
        .filter_map(|p| {
            dapi_post(c, site, &|name: &str| -> String {
                p.attribute(name).map(String::from).or_else(|| p.children().find(|n| n.has_tag_name(name)).and_then(|n| n.text()).map(String::from)).unwrap_or_default()
            })
        })
        .collect();
    Ok((slides, posts.len()))
}

// Safebooru's XML gives every post rating "q" (seen 29.11.2026), so it is read as JSON, which has the real rating.
// No results is an empty answer, not "[]".
fn safebooru(c: &Config, body: &str) -> Result<(Vec<Slide>, usize), String> {
    if body.trim().is_empty() {
        return Ok((vec![], 0));
    }
    let posts = json_posts(body, None)?;
    let slides = posts
        .iter()
        .filter_map(|p| {
            dapi_post(c, Site::Safebooru, &|name: &str| {
                let name = match name {
                    "md5" => "hash",
                    "created_at" => "change",
                    other => other,
                };
                match &p[name] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                }
            })
        })
        .collect();
    Ok((slides, posts.len()))
}

fn dapi_post(c: &Config, site: Site, field: &dyn Fn(&str) -> String) -> Option<Slide> {
    let (file, preview) = (field("file_url"), field("preview_url"));
    if file.is_empty() {
        return None;
    }
    let tags = field("tags");
    let tags = tags.trim().to_string();
    let kind = c.accepts(&file, Some(&field("rating")), &tags, field("score").parse().ok())?;
    let id = field("id");
    let fix = |u: &str| if let Some(rest) = u.strip_prefix("//") { format!("https://{rest}") } else { u.to_string() };
    let view = format!("{}/index.php?page=post&s=view&id={id}", site.url());
    Some(Slide {
        explicit: field("rating").starts_with('e'),
        safe: safe_rating(&field("rating")),
        site_id: site.id().into(),
        preview_file_url: if site == Site::Safebooru || preview.is_empty() { fix(&file) } else { fix(&preview) },
        viewable_website_post_url: view,
        width: field("width").parse().unwrap_or(0),
        height: field("height").parse().unwrap_or(0),
        date: iso_date(&field("created_at")),
        score: field("score").parse().unwrap_or(0),
        media_type: kind,
        md5: field("md5"),
        tags,
        file_url: fix(&file),
        id: Value::String(id),
        sources: web_sources(Some(field("source").as_str())),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_terms_become_age_filters() {
        let day = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(hot_span(day("2026-11-29"), "day", 1), (day("2026-11-28"), day("2026-11-28")));
        assert_eq!(hot_span(day("2026-11-29"), "week", 2), (day("2026-11-09"), day("2026-11-15")));
        let (first, last) = hot_span(chrono::Local::now().date_naive(), "week", 1);
        assert_eq!(site_query(Site::E621, "order:score hot:week-1"), format!("order:score date:{first}..{last}"));
        assert_eq!(site_query(Site::Rule34, "order:score hot:week-1"), "sort:score");
        assert_eq!(site_query(Site::E621, "order:score hot:week"), "order:score date:week");
        assert_eq!(site_query(Site::Danbooru, "order:score hot:month"), "order:score age:<1mo");
        assert_eq!(site_query(Site::Rule34, "order:score hot:day"), "sort:score");
    }

    #[test]
    fn tag_suggestions_of_every_kind_of_answer() {
        assert_eq!(parse_tag_suggestions(r#"[{"name":"landscape","post_count":41}]"#), [("landscape".to_string(), 41)]);
        assert_eq!(parse_tag_suggestions(r#"[{"name":"sky","count":7}]"#), [("sky".to_string(), 7)]);
        assert_eq!(parse_tag_suggestions(r#"[{"value":"sea","post_count":"12"}]"#), [("sea".to_string(), 12)]);
        assert_eq!(parse_tag_suggestions(r#"[{"label":"landsknecht_(a) (62)","value":"landsknecht_(a)"}]"#), [("landsknecht_(a)".to_string(), 62)]);
        assert_eq!(parse_tag_suggestions(r#"{"tags":[{"name":"long hair","images":3}]}"#), [("long_hair".to_string(), 3)]);
        assert!(parse_tag_suggestions(r#"{"tags":[]}"#).is_empty() && parse_tag_suggestions("<html>").is_empty());
    }

    fn config() -> Config {
        Config { images: true, gifs: true, videos: true, blacklist: ["bad".to_string()].into(), ..Default::default() }
    }

    #[test]
    fn safebooru_json_has_the_real_rating() {
        let body = r#"[{"preview_url":"https:\/\/safebooru.org\/thumbnails\/1\/thumbnail_a.jpg","file_url":"https:\/\/safebooru.org\/images\/1\/a.jpg","hash":"abc","width":868,"height":1200,"id":7358940,"change":1795919432,"rating":"general","score":null,"tags":"1girl solo","source":""},
            {"file_url":"https:\/\/safebooru.org\/images\/1\/b.jpg","id":2,"rating":"questionable","tags":"x"}]"#;
        let c = Config { safe: true, ..config() };
        let (slides, count) = parse(&c, Site::Safebooru, body).unwrap();
        assert_eq!((slides.len(), count), (1, 2));
        let s = &slides[0];
        assert_eq!((s.md5.as_str(), s.width, s.id.as_str()), ("abc", 868, Some("7358940")));
        assert!(s.date.starts_with("2026-"));
        assert_eq!(parse(&c, Site::Safebooru, "").unwrap().1, 0);
    }

    #[test]
    fn blacklist_lines_as_on_e621() {
        // Off: every word hides on its own, as before.
        let (tags, rules) = blacklist("a b\nc", false);
        assert_eq!((tags.len(), rules.len()), (3, 0));
        let text = "Gore\nferal solo -male\n~fox ~wolf rating:e\ntype:webm score:<0\nscore:>=100 -favorite\n-just_not";
        let (tags, rules) = blacklist(text, true);
        assert_eq!((tags.into_iter().collect::<Vec<_>>(), rules.len()), (vec!["gore".to_string()], 4));
        let c = Config { blacklist: blacklist(text, true).0, blacklist_rules: rules, ..config() };
        let hidden = |tags: &str, rating: &str, file: &str, score: i64| c.accepts(file, Some(rating), tags, Some(score)).is_none();
        assert!(hidden("gore x", "s", "a.jpg", 5));
        assert!(hidden("feral solo", "s", "a.jpg", 5) && !hidden("feral solo male", "s", "a.jpg", 5) && !hidden("feral", "s", "a.jpg", 5));
        assert!(hidden("wolf", "e", "a.png", 5) && !hidden("wolf", "s", "a.png", 5) && !hidden("cat", "e", "a.png", 5));
        assert!(hidden("x", "s", "https://x/a.webm?1", -2) && !hidden("x", "s", "a.webm", 0) && !hidden("x", "s", "a.mp4", -2));
        assert!(hidden("x", "s", "a.jpg", 100) && !hidden("x", "s", "a.jpg", 99) && !hidden("x favorite", "s", "a.jpg", 100));
        // A line of only exceptions hides nothing; your own files have no score.
        assert!(!hidden("anything", "s", "a.jpg", 5) && !c.is_blacklisted("x", "a.jpg"));
    }

    #[test]
    fn hidden_posts_are_counted_by_reason() {
        let c = Config { videos: false, safe: true, ..config() };
        take_hidden();
        assert!(c.accepts("a.jpg", Some("s"), "bad x", None).is_none());
        assert!(c.accepts("a.jpg", Some("e"), "x", None).is_none());
        assert!(c.accepts("a.webm", Some("s"), "x", None).is_none());
        assert!(c.accepts("a.jpg", Some("s"), "bad", None).is_none());
        assert!(c.accepts("a.jpg", Some("s"), "x", None).is_some());
        let h = take_hidden();
        assert_eq!(h, [2, 1, 1]);
        assert_eq!(hidden_reason(h), "hidden: 2 by the blacklist, 1 by rating, 1 by media type");
        assert_eq!(hidden_reason([0; 3]), "");
        assert_eq!(take_hidden(), [0; 3]);
    }

    #[test]
    fn query_terms_per_site() {
        assert_eq!(site_query(Site::E621, "cat sort:score"), "cat order:score");
        assert_eq!(site_query(Site::Rule34, "cat rating:safe order:score_desc"), "cat rating:safe sort:score_desc");
        assert_eq!(site_query(Site::Derpibooru, "pony rating:s sort:score"), "pony safe");
        assert_eq!(site_query(Site::Gelbooru, "x rating:q"), "x rating:questionable");
    }

    #[test]
    fn philomena_query_form() {
        assert_eq!(philomena_query("rainbow_dash safe aspect_ratio:1.0"), "rainbow dash,safe,aspect_ratio:1.0");
    }

    #[test]
    fn pool_links() {
        assert_eq!(pool_id("pool:17870"), Some(17870));
        assert_eq!(pool_id("https://e621.net/pools/5?x=1"), Some(5));
        assert_eq!(pool_id("cat pool:1"), None);
    }

    #[test]
    fn e621_posts() {
        let body = r#"{"posts":[
          {"id":1,"created_at":"2024-01-01T12:00:00.000+00:00","score":{"total":7},"rating":"s","file":{"url":"https://static1.e621.net/data/aa/bb/aabb.jpg","md5":"aabb","width":10,"height":20,"ext":"jpg"},"preview":{"url":"https://p/x.jpg"},"sample":{"url":null},"tags":{"general":["cat","bad"],"artist":["me"]}},
          {"id":2,"created_at":"2024-01-01T12:00:00.000+00:00","score":{"total":1},"rating":"e","file":{"url":null,"md5":"ccddee","ext":"webm"},"preview":{"url":null},"tags":{"general":["dog"]}},
          {"id":3,"created_at":"2024-01-01T12:00:00.000+00:00","score":{"total":1},"rating":"e","file":{"url":null,"md5":"ccddee","ext":"webm"},"preview":{"url":null},"tags":{"general":["dog"]}}]}"#;
        let (slides, n) = parse(&config(), Site::E621, body).unwrap();
        assert_eq!(n, 3);
        // Post 1 has a blacklisted tag; 2 and 3 get their URL from the md5.
        assert_eq!(slides.len(), 2);
        assert_eq!(slides[0].file_url, "https://static1.e621.net/data/cc/dd/ccddee.webm");
        assert_eq!(slides[0].media_type, MediaType::Video);
        let only_safe = Config { safe: true, ..config() };
        assert_eq!(parse(&only_safe, Site::E621, body).unwrap().0.len(), 0);
    }

    #[test]
    fn e621_posts_since_november_2026() {
        let body = r#"[{"id":4,"created_at":"2026-11-18T12:31:38.309-05:00","rating":"s","stats":{"score":{"total":9}},
          "files":{"meta":{"md5":"b32f","ext":"jpg","has_sample":true},"original":{"width":20,"height":30,"url":"https://static1.e621.net/data/b3/2f/b32f.jpg"},
          "preview":{"jpg":"https://static1.e621.net/data/preview/b3/2f/b32f.jpg"},"sample":{"jpg":"https://static1.e621.net/data/sample/b3/2f/b32f.jpg"}},
          "tags":["cat","mantis"]}]"#;
        let (slides, n) = parse(&config(), Site::E621, body).unwrap();
        assert_eq!((slides.len(), n), (1, 1));
        let s = &slides[0];
        assert_eq!(s.file_url, "https://static1.e621.net/data/b3/2f/b32f.jpg");
        assert_eq!(s.preview_file_url, "https://static1.e621.net/data/preview/b3/2f/b32f.jpg");
        assert_eq!(s.sample_file_url.as_deref(), Some("https://static1.e621.net/data/sample/b3/2f/b32f.jpg"));
        assert_eq!((s.width, s.height, s.score, s.tags.as_str(), s.md5.as_str()), (20, 30, 9, "cat mantis", "b32f"));
        assert!(s.tag_groups.is_none());
        let old = e621_old_posts(serde_json::from_str(body).unwrap());
        assert_eq!(old["posts"][0]["preview"]["url"], "https://static1.e621.net/data/preview/b3/2f/b32f.jpg");
        // A small picture has no sample of its own: e621 gives the original there, and the wide tiles use it.
        let small = body.replace("\"has_sample\":true", "\"has_sample\":false").replace("data/sample/b3/2f/b32f.jpg", "data/b3/2f/b32f.jpg");
        let s = &parse(&config(), Site::E621, &small).unwrap().0[0];
        assert_eq!(s.sample_file_url.as_deref(), Some("https://static1.e621.net/data/b3/2f/b32f.jpg"));
    }

    #[test]
    fn e621_video_samples() {
        let body = r#"[{"id":5,"rating":"s","tags":["cat"],"files":{"meta":{"md5":"c0","ext":"webm"},"original":{"url":"https://static1.e621.net/data/c0.webm"},
          "video":{"samples":{"480p":{"url":"https://static1.e621.net/data/sample/c0_480p.mp4"},"720p":{"url":"https://static1.e621.net/data/sample/c0_720p.mp4"}}}}}]"#;
        let s = &parse(&config(), Site::E621, body).unwrap().0[0];
        assert_eq!(s.video_samples[0].as_deref(), Some("https://static1.e621.net/data/sample/c0_480p.mp4"));
        assert_eq!(s.video_samples[1].as_deref(), Some("https://static1.e621.net/data/sample/c0_720p.mp4"));
        // Not saved with a favorite.
        assert!(!serde_json::to_string(s).unwrap().contains("480p"));
    }

    #[test]
    fn post_links() {
        let body = r#"[{"id":4,"rating":"s","files":{"meta":{"md5":"b","ext":"jpg"},"original":{"url":"https://static1.e621.net/data/b.jpg"}},
          "tags":["cat"],"pools":[59400],"relationships":{"parent_id":3,"children":[]},"description":"  A cat.\n",
          "sources":["https://www.furaffinity.net/view/1/","-https://gone.example/","file:///C:/x","not a url"]}]"#;
        let s = &parse(&config(), Site::E621, body).unwrap().0[0];
        assert_eq!((s.pools.as_slice(), s.parent, s.sources.as_slice()), (&[59400][..], Some(3), &["https://www.furaffinity.net/view/1/".to_string()][..]));
        assert_eq!(s.family_search().as_deref(), Some("~id:3 ~parent:3 order:id_asc"));
        assert_eq!(s.description, "A cat.");
        assert!(!serde_json::to_string(s).unwrap().contains("A cat"));
        let body = r#"[{"id":5,"rating":"g","file_url":"/a.png","tag_string":"a","has_children":true,"source":"https://x.com/a/status/1"}]"#;
        let s = &parse(&config(), Site::Danbooru, body).unwrap().0[0];
        assert_eq!((s.parent, s.sources.len()), (None, 1));
        assert_eq!(s.family_search().as_deref(), Some("parent:5 order:id_asc"));
    }

    #[test]
    fn danbooru_general_counts_as_safe() {
        let body = r#"[{"id":5,"rating":"g","file_url":"/data/a.png","preview_file_url":"/p.jpg","tag_string":"a b","tag_string_artist":"x","md5":"m","score":3,"image_width":1,"image_height":2,"created_at":"2024-01-01T00:00:00.000-05:00"},
            {"id":6,"rating":"s","file_url":"/data/b.png","tag_string":"a","md5":"n"}]"#;
        let c = Config { safe: true, ..config() };
        let (slides, _) = parse(&c, Site::Danbooru, body).unwrap();
        assert_eq!(slides[0].file_url, "https://danbooru.donmai.us/data/a.png");
        assert_eq!(slides[0].tag_groups.as_ref().unwrap()["artist"][0], "x");
        // Sensitive passes the filter but isn't safe to present (beta 126).
        assert_eq!(slides.iter().map(|s| s.safe).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn philomena_rating_from_tags() {
        let body = r#"{"images":[{"id":9,"representations":{"full":"https://f/a.png","thumb":"https://f/t.png"},"tags":["safe","rainbow dash"],"width":1,"height":1,"score":2,"created_at":"2024-01-01T00:00:00Z","sha512_hash":"h"}]}"#;
        let (slides, _) = parse(&Config { explicit: true, ..config() }, Site::Derpibooru, body).unwrap();
        assert!(slides.is_empty());
        let (slides, _) = parse(&config(), Site::Derpibooru, body).unwrap();
        assert_eq!(slides[0].tags, "safe rainbow_dash");
        assert!(slides[0].safe);
        let dark = body.replace(r#""safe","#, r#""safe","grimdark","#);
        assert!(!parse(&config(), Site::Derpibooru, &dark).unwrap().0[0].safe);
    }

    #[test]
    fn xml_attributes_and_elements() {
        let attrs = r#"<posts><post id="1" file_url="//img/a.jpg" preview_url="//img/t.jpg" tags=" a b " rating="s" width="3" height="4" score="5" md5="m" created_at="Mon Jan 01 12:00:00 +0000 2024"/></posts>"#;
        let (slides, n) = parse(&config(), Site::Xbooru, attrs).unwrap();
        assert_eq!((n, slides[0].file_url.as_str(), slides[0].tags.as_str()), (1, "https://img/a.jpg", "a b"));
        let elements = "<posts><post><id>2</id><file_url>https://i/b.gif</file_url><preview_url>https://i/t.jpg</preview_url><tags>x</tags><md5>q</md5></post></posts>";
        assert_eq!(parse(&config(), Site::Gelbooru, elements).unwrap().0[0].media_type, MediaType::Gif);
        let error = "<response><error>Missing authentication.</error></response>";
        assert!(parse(&config(), Site::Rule34, error).unwrap_err().starts_with("Missing authentication."));
    }

    #[test]
    fn gelbooru_rating_is_filtered() {
        let post = |id: u32, rating: &str| format!("<post><id>{id}</id><file_url>https://i/{id}.jpg</file_url><tags>x</tags><rating>{rating}</rating></post>");
        let body = format!("<posts>{}{}{}</posts>", post(1, "general"), post(2, "explicit"), post(3, "sensitive"));
        let (slides, _) = parse(&Config { safe: true, ..config() }, Site::Gelbooru, &body).unwrap();
        assert_eq!(slides.iter().map(|s| (s.id.to_string(), s.safe)).collect::<Vec<_>>(), [("\"1\"".into(), true), ("\"3\"".into(), false)]);
    }

    #[test]
    fn wallhaven_wallpapers() {
        let body = r#"{"data":[{"id":"gwvld7","url":"https://wallhaven.cc/w/gwvld7","favorites":4,"purity":"sfw","category":"general","dimension_x":5279,"dimension_y":2823,
            "created_at":"2026-11-29 16:30:26","path":"https://w.wallhaven.cc/full/gw/wallhaven-gwvld7.jpg","thumbs":{"original":"https://th.wallhaven.cc/orig/gw/gwvld7.jpg"}},
            {"id":"x","purity":"sketchy","category":"anime","path":"https://w.wallhaven.cc/full/x.png"}],"meta":{"current_page":1}}"#;
        let (slides, n) = parse(&config(), Site::Wallhaven, body).unwrap();
        let s = &slides[0];
        assert_eq!((n, s.width, s.score, s.tags.as_str(), s.safe), (2, 5279, 4, "general sfw", true));
        assert_eq!((s.preview_file_url.as_str(), s.date.as_str()), ("https://th.wallhaven.cc/orig/gw/gwvld7.jpg", "2026-11-29T16:30:26.000Z"));
        assert_eq!(parse(&Config { safe: true, ..config() }, Site::Wallhaven, body).unwrap().0.len(), 1);
    }

    #[test]
    fn inkbunny_submissions() {
        let body = r#"{"sid":"x","page":1,"pages_count":3,"submissions":[
            {"submission_id":"3996298","username":"DarkGeode","create_datetime":"2026-12-01 02:46:50.052711+00","mimetype":"image/jpeg","rating_id":"0","type_name":"Picture/Pinup",
             "file_url_full":"https://de.ib.metapix.net/files/full/6250/a.jpg","file_url_screen":"https://de.ib.metapix.net/files/screen/6250/a.jpg","thumbnail_url_huge_noncustom":"https://de.ib.metapix.net/files/preview/6250/a.jpg"},
            {"submission_id":"2","username":"b","mimetype":"video/mp4","rating_id":"2","type_name":"Video - Animation","file_url_full":"https://de.ib.metapix.net/files/full/1/b.mp4"},
            {"submission_id":"3","username":"c","mimetype":"text/plain","rating_id":"0","type_name":"Writing - Document","file_url_full":"https://de.ib.metapix.net/files/full/1/c.txt"}]}"#;
        let (slides, n) = parse(&config(), Site::Inkbunny, body).unwrap();
        assert_eq!((slides.len(), n), (2, 3));
        let s = &slides[0];
        assert_eq!((s.tags.as_str(), s.date.as_str(), s.safe, s.viewable_website_post_url.as_str()), ("darkgeode picture/pinup", "2026-12-01T02:46:50.000Z", true, "https://inkbunny.net/s/3996298"));
        assert_eq!((slides[1].media_type, slides[1].explicit, slides[1].sample_file_url.is_none()), (MediaType::Video, true, true));
        assert_eq!(parse(&Config { safe: true, ..config() }, Site::Inkbunny, body).unwrap().0.len(), 1);
        assert_eq!(parse(&config(), Site::Inkbunny, r#"{"error_code":2,"error_message":"Invalid Session ID"}"#).unwrap_err(), INKBUNNY_OLD_SESSION);
        assert_eq!(inkbunny_url("a b", "fox rating:e order:score", 2), "https://inkbunny.net/api_search.php?sid=a%20b&text=fox&keywords=yes&title=no&description=no&submissions_per_page=100&page=2");
    }

    #[test]
    fn sites_of_your_own() {
        assert_eq!(custom_address(" https://Booru.example.org:8080/gallery/?x=1 "), Some(("https://booru.example.org:8080/gallery".into(), "booru.example.org:8080/gallery".into())));
        assert_eq!(custom_address("ftp://x.org"), None);
        let list: Vec<Value> = serde_json::from_str(r#"[{"url":"https://konachan.net/","engine":"moebooru"},{"url":"https://konachan.net","engine":"danbooru"},
            {"url":"https://g.example.org","engine":"gelbooru"},{"url":"https://d.example.org","engine":"danbooru"},{"url":"x","engine":"danbooru"},{"url":"https://s.example.org","engine":"no such"}]"#).unwrap();
        set_custom(&list);
        let site = Site::from_id("custom:konachan.net").unwrap();
        assert_eq!((site.kind(), site.name(), site.url(), site.beta()), (Site::Konachan, "konachan.net", "https://konachan.net", Some("betaCustomSites")));
        assert_eq!(Site::all().iter().filter(|s| matches!(s, Site::Custom(_))).count(), 3);
        assert_eq!(Site::all().last(), Some(&Site::Local));
        let cursor = |site| Cursor::new(site);
        let keyed = Config { gelbooru_user: "me".into(), gelbooru_key: "secret".into(), ..config() };
        assert_eq!(request_url(&keyed, &cursor(site), "sky").unwrap(), "https://konachan.net/post.json?tags=sky&page=1&limit=100");
        // Another site's keys never go to one of your own.
        let gelbooru = Site::from_id("custom:g.example.org").unwrap();
        assert_eq!(request_url(&keyed, &cursor(gelbooru), "sky").unwrap(), "https://g.example.org/index.php?page=dapi&s=post&q=index&tags=sky&pid=0&limit=100");
        let danbooru = Site::from_id("custom:d.example.org").unwrap();
        let body = r#"[{"id":5,"rating":"g","file_url":"/data/a.png","tag_string":"a","md5":"m"}]"#;
        let s = &parse(&config(), danbooru, body).unwrap().0[0];
        assert_eq!((s.site_id.as_str(), s.file_url.as_str(), s.viewable_website_post_url.as_str()), ("custom:d.example.org", "https://d.example.org/data/a.png", "https://d.example.org/posts/5"));
        // A Shimmie: addresses from its root, no rating (the filter lets it through), not explicit.
        set_custom(&serde_json::from_str::<Vec<Value>>(r#"[{"url":"https://sh.example.org/gallery","engine":"shimmie"}]"#).unwrap());
        let shimmie = Site::from_id("custom:sh.example.org/gallery").unwrap();
        let body = "<posts><post id='6605' file_name='boned.jpg' file_url='/gallery/_images/2e/6605.jpg' preview_url='/gallery/_thumbs/2e/thumb.jpg' rating='?' tags='a'/></posts>";
        let s = &parse(&Config { safe: true, ..config() }, shimmie, body).unwrap().0[0];
        assert_eq!((s.file_url.as_str(), s.preview_file_url.as_str(), s.explicit), ("https://sh.example.org/gallery/_images/2e/6605.jpg?jpg", "https://sh.example.org/gallery/_thumbs/2e/thumb.jpg", false));
    }

    #[test]
    fn paheal_posts() {
        let body = "<posts count='461' offset='0'><post id='7524154' md5='f3e7' file_name='a b.PNG' file_url='https://r34i.paheal-cdn.net/f3/e7/f3e7' height='2000' width='3200' \
            preview_url='https://r34t.paheal.net/f3/e7/f3e7' rating='?' date='2020-08-05 02:02:04.533563' tags='AI-generated Fox' source='https://x.example/a' score='0' author='u'/>\
            <post id='2' file_name='v.webm' file_url='https://r34i.paheal-cdn.net/aa/bb/aabb' tags='Bad' date='2026-11-25 23:59:21'/><post id='3' file_name='noending' file_url='https://x/y'/></posts>";
        let (slides, n) = parse(&config(), Site::Paheal, body).unwrap();
        assert_eq!((slides.len(), n), (1, 3));
        let s = &slides[0];
        assert_eq!((s.file_url.as_str(), s.media_type, s.tags.as_str()), ("https://r34i.paheal-cdn.net/f3/e7/f3e7?png", MediaType::Image, "ai-generated fox"));
        assert_eq!((s.viewable_website_post_url.as_str(), s.date.as_str(), s.width, s.explicit), ("https://rule34.paheal.net/post/view/7524154", "2020-08-05T02:02:04.000Z", 3200, true));
        // All of it is explicit, and a video's kind comes from its file's name.
        assert!(parse(&Config { safe: true, ..config() }, Site::Paheal, body).unwrap().0.is_empty());
        let video = body.replace("tags='Bad'", "tags='x'");
        assert_eq!(parse(&config(), Site::Paheal, &video).unwrap().0[1].media_type, MediaType::Video);
        assert_eq!(site_query(Site::Paheal, "fox rating:explicit sort:score"), "fox  order:score");
        assert_eq!(parse_tag_suggestions(r#"{"landscape":{"newtag":null,"count":2},"Land scaping":{"count":1}}"#), [("landscape".to_string(), 2), ("Land_scaping".to_string(), 1)]);
        assert!(parse_tag_suggestions(r#"{"success":false,"message":"x"}"#).is_empty());
        // HTML's named characters, which XML doesn't know.
        let named = "<posts><post id='4' file_name='303 sin t&iacute;tulo.png' file_url='https://i/b' tags='Pok&eacute;mon &Ouml; a&hellip; b&amp;c'/></posts>";
        assert_eq!(parse(&config(), Site::Paheal, named).unwrap().0[0].tags, "pokémon ö a&hellip; b&c");
    }

    #[test]
    fn only_web_addresses() {
        let post = |id: u32, file: &str| format!("<post><id>{id}</id><file_url>{file}</file_url><preview_url>https://i/t.jpg</preview_url><tags>x</tags></post>");
        let body = format!("<posts>{}{}{}</posts>", post(1, "https://i/a.jpg"), post(2, "C:/Windows/win.ini.png"), post(3, "file:///C:/a.png"));
        let (slides, n) = parse(&config(), Site::Gelbooru, &body).unwrap();
        assert_eq!((slides.len(), n), (1, 3));
        let body = r#"[{"id":5,"rating":"g","file_url":"httpx:C:/a.png","preview_file_url":"/p.jpg","tag_string":"a","md5":"m"}]"#;
        assert!(parse(&config(), Site::Danbooru, body).unwrap().0.is_empty());
    }
}
