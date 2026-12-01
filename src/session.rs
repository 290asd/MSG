// A search across the ticked sites: reads a page from each, filters, drops duplicates, sorts what came in
// and keeps the list. Ported from js/objects/sites_manager.js. The window asks for more pages as the
// slideshow nears the end of what is loaded.
use super::files;
use super::net;
use super::sites::{self, Config, Cursor, Pool, Site};
use super::slide::Slide;
use crate::store::Store;
use regex::{Regex, RegexBuilder};
use reqwest::Client;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc::Sender, Arc, Mutex};

/// Shared by everything that talks to the network: the runtime the work runs on, the client and the settings.
/// `wake` tells the window (or the terminal) that something arrived; the shared code knows nothing of egui.
#[derive(Clone)]
pub struct Engine {
    pub rt: tokio::runtime::Handle,
    pub client: Client,
    pub store: Arc<Store>,
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

impl Engine {
    pub fn wake(&self) {
        (self.wake)()
    }
}

pub fn config(store: &Store) -> Config {
    let flag = |key: &str| store.flag(key);
    let text = |key: &str| store.string(key).unwrap_or_default();
    let (blacklist, blacklist_rules) = sites::blacklist(&text("blacklist"), flag("betaBlacklistLines"));
    Config {
        images: flag("includeImages"),
        gifs: flag("includeGifs"),
        videos: flag("includeWebms"),
        explicit: flag("includeExplicit"),
        questionable: flag("includeQuestionable"),
        safe: flag("includeSafe"),
        blacklist,
        blacklist_rules,
        hot_rank: flag("algoHotRank"),
        derpibooru_key: text("derpibooruApiKey"),
        tantabus_key: text("tantabusApiKey"),
        gelbooru_user: text("gelbUserId"),
        gelbooru_key: text("gelbApiKey"),
        rule34_user: text("rule34UserId"),
        rule34_key: text("rule34ApiKey"),
    }
}

/// The sites ticked in `sitesToSearch` (Safebooru when nothing is saved, as in the web version).
pub fn ticked_sites(store: &Store) -> Vec<Site> {
    match store.get("sitesToSearch") {
        Some(Value::Object(map)) => Site::ALL
            .into_iter()
            .filter(|s| map.get(s.id()).and_then(Value::as_bool) == Some(true) && s.beta().is_none_or(|beta| store.flag(beta)))
            .collect(),
        _ => vec![Site::Safebooru],
    }
}

/// settings.json → readingList: the followed searches (artists, tags), the sites each is searched on, and whether
/// it is paused (beta 20: kept on the list but not read).
pub fn following(store: &Store) -> Vec<(String, Vec<Site>, bool)> {
    let list = store.get("readingList").and_then(|v| v.as_array().cloned()).unwrap_or_default();
    list.iter()
        .filter_map(|e| Some((e["tags"].as_str()?.to_string(), e["sites"].as_array()?.iter().filter_map(|s| s.as_str().and_then(Site::from_id)).collect(), e["paused"] == true)))
        .collect()
}

/// The followed searches that are read: all but the paused ones.
pub fn reading_list(store: &Store) -> Vec<(String, Vec<Site>)> {
    following(store).into_iter().filter(|f| !f.2).map(|(tags, sites, _)| (tags, sites)).collect()
}

/// What background work tells the window.
pub enum Msg {
    Batch(Batch),
    /// A short line for the user (errors, results).
    Notice(String),
    /// A favorites import, one site at a time: a progress line and, at the end, the slides found.
    Progress(String),
    Imported { site: String, slides: Vec<Slide> },
    /// A background job changed the settings file (offline copies): reread what depends on it.
    Downloaded(String),
    /// The first result of a quick search, for its card on the front page.
    Cover { key: String, slide: Box<Slide> },
    /// Find pools in favorites: the pools that weren't saved yet.
    Pools(Vec<Value>),
    /// The tag categories of e621 favorites saved without them (post id → categories).
    TagGroups(HashMap<String, Map<String, Value>>),
    /// Tags for the word being typed in the search box; `token` tells which typing they answer.
    Suggestions { token: u64, tags: Vec<(String, u64)> },
    /// libmpv was fetched (update::install_mpv): the window makes the video player now.
    VideoReady,
    /// A search to start on one site (similar posts).
    Search { text: String, site: Site },
    /// The saved pools' page counts on e621 now (beta 31), by pool id.
    PoolCounts(HashMap<u64, usize>),
    /// A post's notes (beta 43).
    Notes { key: (String, String), notes: Vec<Note> },
    /// The For you page's searches and ranking, for the search of `generation` (algorithms 24), what they were made
    /// of (for its chart), and the tag it tries out.
    ForYou { generation: u64, queries: Vec<String>, ranking: Arc<Ranking>, tags: ForYouTags, trial: Option<String> },
    /// A pasted list checked on e621: the names to follow (renamed ones by their new name), those e621 doesn't
    /// know, and why it couldn't be asked.
    Follow { names: Vec<String>, unknown: Vec<String>, error: Option<String> },
}

/// Beta (18): the names in a pasted list, each once: one a line, or separated by commas or spaces; an exported
/// favorites line (`name|…`); a link with `tags=` or `name=` in it (e621, Danbooru).
pub fn follow_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split('|').next().unwrap_or_default();
        for word in line.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()) {
            let name = match net::web_url(word) {
                Some(url) => url.query_pairs().find(|(k, _)| k == "tags" || k == "name").map(|(_, v)| v.trim().to_string()),
                None => Some(word.trim_matches(['"', '\'']).to_string()),
            };
            if let Some(name) = name.map(|n| n.to_lowercase()).filter(|n| !n.is_empty() && !names.contains(n)) {
                names.push(name);
            }
        }
    }
    names
}

/// Beta (18): which names e621 knows, as a tag with posts or as an old name of one (an alias: then the new name is
/// followed). A search of several words (from a link) is followed as it is. Answers with Msg::Follow; if e621 can't
/// be asked, all the names are left in the box.
pub fn check_follows(engine: &Engine, tx: Sender<Msg>, names: Vec<String>) {
    let _ = tx.send(Msg::Progress("Checking the names on e621…".into()));
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        use super::downloads::e621_json;
        let mut known: HashMap<String, String> = names.iter().filter(|n| n.contains(' ')).map(|n| (n.clone(), n.clone())).collect();
        let words: Vec<String> = names.iter().filter(|n| !n.contains(' ')).cloned().collect();
        let mut error = None;
        for chunk in words.chunks(100) {
            let list = urlencoding::encode(&chunk.join(",")).into_owned();
            // An empty answer is an object, not a list.
            match e621_json(&engine, &format!("/tags.json?limit=320&search%5Bname%5D={list}")).await {
                Ok(tags) => known.extend(tags.as_array().into_iter().flatten().filter(|t| t["post_count"].as_u64() > Some(0)).filter_map(|t| t["name"].as_str()).map(|n| (n.to_string(), n.to_string()))),
                Err(e) => error = Some(e),
            }
            match e621_json(&engine, &format!("/tag_aliases.json?limit=320&search%5Bstatus%5D=active&search%5Bantecedent_name%5D={list}")).await {
                Ok(aliases) => known.extend(aliases.as_array().into_iter().flatten().filter_map(|a| Some((a["antecedent_name"].as_str()?.to_string(), a["consequent_name"].as_str()?.to_string())))),
                Err(e) => error = Some(e),
            }
        }
        let msg = if error.is_some() {
            Msg::Follow { names: vec![], unknown: names, error }
        } else {
            let (found, unknown): (Vec<String>, Vec<String>) = names.into_iter().partition(|n| known.contains_key(n));
            Msg::Follow { names: found.iter().map(|n| known[n].clone()).collect(), unknown, error }
        };
        let _ = tx.send(msg);
        let _ = tx.send(Msg::Progress(String::new()));
        engine.wake();
    });
}

/// Beta: e621's posts like this one (`/posts/<id>/similar/…`), as a search of their ids. By other artists first
/// (that one gives nothing on e621.net yet, 29.11.2026), then by the same artist.
pub fn similar(engine: &Engine, tx: Sender<Msg>, id: u64) {
    if engine.store.flag("offlineMode") {
        let _ = tx.send(Msg::Notice("Offline mode is on.".into()));
        return;
    }
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        let mut ids: Vec<u64> = Vec::new();
        for mode in ["tags", "artist"] {
            match super::downloads::e621_json(&engine, &format!("/posts/{id}/similar/{mode}.json?limit=20")).await {
                Ok(answer) => ids.extend(answer["results"].as_array().into_iter().flatten().filter_map(|r| r["post_id"].as_u64()).filter(|i| !ids.contains(i)).collect::<Vec<_>>()),
                Err(e) => {
                    let _ = tx.send(Msg::Notice(e));
                }
            }
        }
        let _ = tx.send(if ids.is_empty() {
            Msg::Notice("e621 found nothing like this post.".into())
        } else {
            Msg::Search { text: format!("id:{}", ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")), site: Site::E621 }
        });
        engine.wake();
    });
}

/// Asks the sites for tags starting with `word`: together, the most used first. A site that fails is just left out.
/// A new word cancels the requests still waiting for the last one.
pub fn suggest_tags(engine: &Engine, tx: Sender<Msg>, sites: Vec<Site>, word: String, token: u64) {
    static LAST: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);
    let engine = engine.clone();
    let task = engine.rt.clone().spawn(async move {
        // Dropping the set (when this task is aborted) aborts the requests in it.
        let mut tasks = tokio::task::JoinSet::new();
        let hydrus = || Some(format!("{}/add_tags/search_tags?search={}&tag_display_type=display", super::hydrus::base(&engine.store)?, urlencoding::encode(&word.replace('_', " "))));
        let urls: Vec<String> = sites.into_iter().filter_map(|site| if site == Site::Hydrus { hydrus() } else { sites::tag_suggestions_url(site, &word) }).collect();
        for url in urls {
            let engine = engine.clone();
            tasks.spawn(async move { net::get_text(&engine.client, &engine.store, &url).await.map(|body| sites::parse_tag_suggestions(&body)).unwrap_or_default() });
        }
        let mut counts: HashMap<String, u64> = HashMap::new();
        while let Some(found) = tasks.join_next().await {
            for (tag, count) in found.unwrap_or_default() {
                *counts.entry(tag).or_default() += count;
            }
        }
        let mut tags: Vec<(String, u64)> = counts.into_iter().collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        tags.truncate(10);
        let _ = tx.send(Msg::Suggestions { token, tags });
        engine.wake();
    });
    if let Some(last) = LAST.lock().unwrap().replace(task.abort_handle()) {
        last.abort();
    }
}

pub struct Batch {
    pub generation: u64,
    pub cursors: Vec<Cursor>,
    pub slides: Vec<Slide>,
    pub warnings: Vec<String>,
    /// The reading list: which followed search each post came from.
    pub owners: HashMap<(String, String), String>,
    /// The last batch of this page: the search can ask for the next one.
    pub done: bool,
}

#[derive(Clone)]
pub struct Search {
    pub generation: u64,
    pub text: String,
    pub slides: Vec<Slide>,
    pub loading: bool,
    // Held here while idle; moved into the task while a page is being read.
    cursors: Vec<Cursor>,
    pub cfg: Config,
    /// Read from this site only, whatever is ticked (a post's family).
    pub only: Option<Site>,
    seen: HashSet<String>,
    include_dupes: bool,
    // What it was started with (each cursor's words and site), to tell whether the settings have changed since.
    basis: Vec<(Option<String>, Site)>,
    /// A front page read from Hydrus first: its tag there (hydrus::front_page).
    pub home: Option<String>,
    /// Pages in a row that added nothing (all hidden or seen): the window reads on by itself only up to DRY_PAGES.
    pub dry: usize,
    /// Beta (35): how many times the list was shuffled. Once it has been, each new page comes shuffled too.
    pub shuffled: u32,
    /// Algorithms (24): the For you page's order; each page comes ordered by it, without the favorites.
    pub rank: Option<Arc<Ranking>>,
}

/// How many pages that add nothing are read on without the user scrolling: a blacklist that hides everything
/// would otherwise read a big search to its end.
pub const DRY_PAGES: usize = 5;

impl Search {
    pub fn new(generation: u64, text: &str, sites: Vec<Site>, store: &Store) -> Search {
        // A pool is read from e621 only, whatever is ticked.
        let sites = if sites::pool_id(text).is_some() { vec![Site::E621] } else { sites };
        Search {
            generation,
            text: text.trim().to_string(),
            slides: vec![],
            loading: false,
            basis: sites.iter().map(|s| (None, *s)).collect(),
            cursors: sites.into_iter().map(Cursor::new).collect(),
            cfg: config(store),
            only: None,
            seen: HashSet::new(),
            include_dupes: store.flag("includeDupes"),
            home: None,
            dry: 0,
            shuffled: 0,
            rank: None,
        }
    }

    /// Algorithms (24): the For you page's searches (on e621) and order, once they are worked out.
    pub fn take_for_you(&mut self, queries: Vec<String>, rank: Arc<Ranking>, trial: Option<String>) {
        // The tag on trial: a few of its best posts of the month.
        let trial = trial.map(|tag| Cursor { query: Some(format!("{tag} order:score date:month")), limit: TRIAL_PAGE, ..Cursor::new(Site::E621) });
        self.cursors = queries.into_iter().map(|q| Cursor { query: Some(q), limit: FOR_YOU_PAGE, ..Cursor::new(Site::E621) }).chain(trial).collect();
        self.basis = self.cursors.iter().map(|c| (c.query.clone(), c.site)).collect();
        self.rank = Some(rank);
        self.loading = false;
    }

    /// Reads what Hydrus keeps under `tag` before the sites.
    pub fn hydrus_first(mut self, tag: &str) -> Search {
        self.cursors.insert(0, Cursor { query: Some(tag.into()), ..Cursor::new(Site::Hydrus) });
        self.basis.insert(0, (Some(tag.into()), Site::Hydrus));
        self.home = Some(tag.into());
        self
    }

    /// The reading list: every entry searched on its own sites, the results together (newest first, a page at a time).
    /// e621's one-word entries go together as `~a ~b …`, 40 words a search (e621's limit): 65 artists are two
    /// requests, not 65 at two a second, so the whole list comes at once.
    pub fn many(generation: u64, entries: &[(String, Vec<Site>)], store: &Store) -> Search {
        Search::many_with(generation, entries, store, "")
    }

    /// The followed searches, each with `extra` words after it (algorithms 25: Hottest's order and age), the e621
    /// ones together as `~a ~b …` within e621's 40 words.
    pub fn many_with(generation: u64, entries: &[(String, Vec<Site>)], store: &Store, extra: &str) -> Search {
        let or_max = 40 - extra.split_whitespace().count().min(39);
        let one_word = |t: &str| !t.is_empty() && !t.contains(char::is_whitespace) && !t.starts_with(['-', '~']) && !t.contains([':', '*']);
        let with = |query: String| if extra.is_empty() { query } else { format!("{query} {extra}") };
        let mut search = Search::new(generation, "", vec![], store);
        let mut words = vec![];
        for (tags, sites) in entries {
            for site in sites {
                if *site == Site::E621 && one_word(tags) {
                    words.push(format!("~{tags}"));
                } else {
                    search.cursors.push(Cursor { query: Some(with(tags.clone())), ..Cursor::new(*site) });
                }
            }
        }
        search.cursors.extend(words.chunks(or_max).map(|w| Cursor { query: Some(with(w.join(" "))), ..Cursor::new(Site::E621) }));
        search.basis = search.cursors.iter().map(|c| (c.query.clone(), c.site)).collect();
        search
    }

    /// Beta (28): posts that come first, before the pages (the front page's throwback favorites); a page doesn't
    /// bring them again.
    pub fn pin(&mut self, slides: Vec<Slide>) {
        for s in &slides {
            self.seen.extend([s.md5.clone(), s.viewable_website_post_url.clone()].into_iter().filter(|k| !k.is_empty()));
        }
        self.slides.extend(slides);
    }

    /// Would give the same posts as `other` (same words, sites and filters): no need to read it again.
    pub fn same_as(&self, other: &Search) -> bool {
        self.text == other.text && self.basis == other.basis && self.cfg == other.cfg && self.include_dupes == other.include_dupes
    }

    /// (id, name, page count) of the e621 pool being read.
    pub fn pool(&self) -> Option<(u64, String, usize)> {
        self.cursors.iter().find_map(|c| c.pool.as_ref()).map(|p| (p.id, p.name.clone(), p.post_ids.len()))
    }

    /// What the filters hid on every site, for an empty result (sites::hidden_reason).
    pub fn hidden(&self) -> sites::Hidden {
        self.cursors.iter().fold([0; 3], |mut sum, c| {
            for (s, n) in sum.iter_mut().zip(c.hidden) {
                *s += n;
            }
            sum
        })
    }

    pub fn has_more(&self) -> bool {
        self.loading || self.cursors.iter().any(|c| !c.exhausted)
    }

    /// Reads the next page of every site that still has results; the answer arrives as `Batch`es.
    /// Finished sites (run out or failed) are not asked again.
    pub fn load_more(&mut self, engine: &Engine, tx: Sender<Msg>) {
        if self.loading || !self.cursors.iter().any(|c| !c.exhausted) {
            return;
        }
        self.loading = true;
        // A front page kept in Hydrus: the sites only after Hydrus has run out.
        let is_home = |c: &Cursor| c.site == Site::Hydrus && c.query.is_some() && c.query == self.home;
        let home_first = self.cursors.iter().any(|c| !c.exhausted && is_home(c));
        let (cursors, finished) = std::mem::take(&mut self.cursors).into_iter().partition(|c| !c.exhausted && (!home_first || is_home(c)));
        self.cursors = finished;
        // For you (algorithms 24) orders its search and follows together: no early batch, or follows could come first.
        let (cfg, text, generation, engine, early) = (self.cfg.clone(), self.text.clone(), self.generation, engine.clone(), self.rank.is_none());
        engine.rt.clone().spawn(async move {
            let tasks: Vec<_> = cursors
                .into_iter()
                .map(|cursor: Cursor| {
                    let (engine, cfg) = (engine.clone(), cfg.clone());
                    let text = cursor.query.clone().unwrap_or_else(|| text.clone());
                    // The reading list asks one site many times: each waits for the site's turn (net::turn).
                    tokio::spawn(async move { fetch_page(&engine, &cfg, cursor, &text).await })
                })
                .collect();
            // What has come in after EARLY goes out at once, so a long reading list (30 e621 entries ≈ 15 s) shows
            // something soon; the rest comes as a second batch when the last answer is in.
            // ponytail: two batches, so the late ones are appended after the early ones, not mixed in by date.
            const EARLY: std::time::Duration = std::time::Duration::from_secs(2);
            let start = std::time::Instant::now();
            let total = tasks.len();
            let mut part = Batch { generation, cursors: vec![], slides: vec![], warnings: vec![], owners: HashMap::new(), done: false };
            let mut sent_early = false;
            for (n, task) in tasks.into_iter().enumerate() {
                if let Ok((cursor, mut got, warning)) = task.await {
                    if let Some(query) = &cursor.query {
                        part.owners.extend(got.iter().map(|s| (s.key(), owner(query, s))));
                    }
                    part.cursors.push(cursor);
                    part.slides.append(&mut got);
                    part.warnings.extend(warning);
                }
                let last = n + 1 == total;
                if last || (early && !sent_early && start.elapsed() >= EARLY && !part.slides.is_empty()) {
                    sent_early = true;
                    let next = Batch { generation, cursors: vec![], slides: vec![], warnings: vec![], owners: HashMap::new(), done: false };
                    let batch = Batch { done: last, ..std::mem::replace(&mut part, next) };
                    let _ = tx.send(Msg::Batch(batch));
                    engine.wake();
                }
            }
        });
    }

    /// Takes in a page's worth: dupes out (by md5), the rest sorted and appended. Returns how many were added.
    pub fn accept(&mut self, batch: Batch) -> usize {
        self.loading = !batch.done;
        self.cursors.extend(batch.cursors);
        let mut fresh: Vec<Slide> = batch
            .slides
            .into_iter()
            // Also the same post from Hydrus and from its site (Hydrus's hash isn't an md5).
            .filter(|s| {
                (self.include_dupes || s.md5.is_empty() || self.seen.insert(s.md5.clone()))
                    && (self.home.is_none() || s.viewable_website_post_url.is_empty() || self.seen.insert(s.viewable_website_post_url.clone()))
            })
            .collect();
        // A pool keeps its own order; For you has its own (algorithms 24), and no favorites.
        if let Some(rank) = &self.rank {
            fresh.retain(|s| !rank.skip.contains(&s.key()));
            fresh.sort_by(|a, b| rank.worth(b).total_cmp(&rank.worth(a)));
        } else if sites::pool_id(&self.text).is_none() {
            let sort = if self.cfg.hot_rank && self.text.contains("hot:") { Sort::Hot } else { sort_method(&self.text) };
            sort_slides(&mut fresh, sort);
        }
        if !batch.owners.is_empty() {
            fresh = spread(fresh, &batch.owners);
        }
        if self.shuffled > 0 {
            use rand::seq::SliceRandom;
            fresh.shuffle(&mut rand::thread_rng());
        }
        let added = fresh.len();
        if added > 0 {
            self.dry = 0;
        } else if batch.done {
            self.dry += 1;
        }
        self.slides.append(&mut fresh);
        added
    }
}

/// The followed search a post came from: in `~a ~b …` the word among its tags.
fn owner(query: &str, slide: &Slide) -> String {
    // The order and age words after them (Hottest from follows) aren't searches of their own.
    let words: Vec<&str> = query.split_whitespace().filter(|w| !w.contains(':')).collect();
    let any_of: Vec<&str> = words.iter().filter_map(|w| w.strip_prefix('~')).collect();
    if any_of.is_empty() || any_of.len() != words.len() {
        return query.to_string();
    }
    any_of.into_iter().find(|w| slide.tags.split(' ').any(|t| t.eq_ignore_ascii_case(w))).unwrap_or(query).to_string()
}

/// How many posts of others come between two of the same followed search, when there are others left.
const SPREAD: usize = 6;

/// Evens out the reading list, so that an artist who posted many at once doesn't fill a part of the mosaic: each
/// time the newest post whose artist wasn't among the last few. When only those are left, they come as they are.
fn spread(slides: Vec<Slide>, owners: &HashMap<(String, String), String>) -> Vec<Slide> {
    let total = slides.len();
    let mut queues: HashMap<&str, std::collections::VecDeque<(usize, Slide)>> = HashMap::new();
    for (n, slide) in slides.into_iter().enumerate() {
        let owner = owners.get(&slide.key()).map_or("", String::as_str);
        queues.entry(owner).or_default().push_back((n, slide));
    }
    let apart = SPREAD.min(queues.len().saturating_sub(1));
    let (mut out, mut recent) = (Vec::with_capacity(total), std::collections::VecDeque::<&str>::new());
    while out.len() < total {
        let newest = |allow: &dyn Fn(&str) -> bool| queues.iter().filter(|(owner, queue)| allow(owner) && !queue.is_empty()).min_by_key(|(_, queue)| queue[0].0).map(|(owner, _)| *owner);
        let Some(owner) = newest(&|owner| !recent.contains(&owner)).or_else(|| newest(&|_| true)) else { break };
        out.extend(queues.get_mut(owner).and_then(|queue| queue.pop_front()).map(|(_, slide)| slide));
        recent.push_back(owner);
        if recent.len() > apart {
            recent.pop_front();
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    NewestFirst,
    OldestFirst,
    ScoreDesc,
    ScoreAsc,
    /// Algorithms (27): Hottest by e621's hot reckoning.
    Hot,
}

/// Algorithms (27): e621's hot reckoning (its post.rb, compute_hotness): the score's tens, and five days of age
/// weigh as much as one of them.
pub fn hotness(slide: &Slide) -> f64 {
    let score = slide.score as f64;
    score.signum() * score.abs().max(1.0).log10() + slide.timestamp() as f64 / 432_000.0
}

pub fn sort_method(text: &str) -> Sort {
    static TERMS: std::sync::LazyLock<Vec<(regex::Regex, Sort)>> = std::sync::LazyLock::new(|| {
        [
            (r"(?:order|sort):(?:id|id_asc)\b", Sort::OldestFirst),
            (r"(?:order|sort):id_desc\b", Sort::NewestFirst),
            (r"(?:order|sort):(?:score|score_desc)\b", Sort::ScoreDesc),
            (r"(?:order|sort):score_asc\b", Sort::ScoreAsc),
        ]
        .into_iter()
        .map(|(pattern, sort)| (RegexBuilder::new(pattern).case_insensitive(true).build().unwrap(), sort))
        .collect()
    });
    TERMS.iter().find(|(re, _)| re.is_match(text)).map_or(Sort::NewestFirst, |(_, sort)| *sort)
}

pub fn sort_slides(slides: &mut [Slide], sort: Sort) {
    match sort {
        Sort::NewestFirst => slides.sort_by_cached_key(|s| std::cmp::Reverse(s.timestamp())),
        Sort::OldestFirst => slides.sort_by_cached_key(|s| s.timestamp()),
        Sort::ScoreDesc => slides.sort_by_key(|s| std::cmp::Reverse(s.score)),
        Sort::ScoreAsc => slides.sort_by_key(|s| s.score),
        Sort::Hot => slides.sort_by(|a, b| hotness(b).total_cmp(&hotness(a))),
    }
}

// One page from one site. A site that fails is finished for this search (its results are missing, the others still show).
async fn fetch_page(engine: &Engine, cfg: &Config, mut cursor: Cursor, text: &str) -> (Cursor, Vec<Slide>, Option<String>) {
    let site = cursor.site;
    let warn = |e: String| {
        let note = if e == "HTTP 429" { " (requests were made too quickly, try again)" } else { "" };
        format!("{}: {e}{note}", site.name())
    };
    if site == Site::Local {
        let (store, cfg, text) = (engine.store.clone(), cfg.clone(), text.to_string());
        let slides = tokio::task::spawn_blocking(move || files::local_slides(&store, &cfg, &text)).await.unwrap_or_default();
        cursor.exhausted = true;
        return (cursor, slides, None);
    }
    if site == Site::Hydrus {
        return super::hydrus::fetch_page(engine, cfg, cursor, text).await;
    }
    if site == Site::E621 && cursor.pool.is_none() {
        if let Some(id) = sites::pool_id(text) {
            match net::get_text(&engine.client, &engine.store, &sites::pool_url(id)).await {
                Ok(body) => match parse_pool(&body) {
                    Some(pool) => cursor.pool = Some(pool),
                    None => {
                        cursor.exhausted = true;
                        return (cursor, vec![], Some(warn("the pool could not be read".into())));
                    }
                },
                Err(e) => {
                    cursor.exhausted = true;
                    return (cursor, vec![], Some(warn(e)));
                }
            }
        }
    }
    let Some(url) = sites::request_url(cfg, &cursor, text) else {
        cursor.exhausted = true;
        return (cursor, vec![], None);
    };
    match net::get_text(&engine.client, &engine.store, &url).await.and_then(|body| {
        sites::take_hidden();
        let parsed = sites::parse(cfg, site, &body);
        // parse is synchronous: what it hid was counted on this thread.
        for (sum, n) in cursor.hidden.iter_mut().zip(sites::take_hidden()) {
            *sum += n;
        }
        parsed
    }) {
        Ok((mut slides, count)) => {
            let limit = cursor.limit;
            cursor.page += 1;
            cursor.exhausted = match &cursor.pool {
                Some(pool) => cursor.page * limit >= pool.post_ids.len(),
                None => count < limit,
            };
            if let Some(pool) = &cursor.pool {
                let position = |s: &Slide| pool.post_ids.iter().position(|id| s.id == *id).unwrap_or(usize::MAX);
                slides.sort_by_key(position);
            }
            (cursor, slides, None)
        }
        Err(e) => {
            cursor.exhausted = true;
            (cursor, vec![], Some(warn(e)))
        }
    }
}

/// The first post the sites give for a search (a quick search's card).
/// It asks in the background, so the user's own searches go first.
pub async fn first_slide(engine: &Engine, sites: Vec<Site>, text: &str) -> Option<Slide> {
    net::BACKGROUND.scope((), async {
        let cfg = config(&engine.store);
        for site in sites.into_iter().filter(|s| *s != Site::Local) {
            let (_, slides, _) = fetch_page(engine, &cfg, Cursor::new(site), text).await;
            if let Some(slide) = slides.into_iter().find(|s| s.media_type != super::slide::MediaType::Video) {
                return Some(slide);
            }
        }
        None
    })
    .await
}

/// Algorithms (24): what the For you page is ordered by: each tag's weight, and the posts that are favorites already.
pub struct Ranking {
    pub weights: HashMap<String, f32>,
    pub skip: HashSet<(String, String)>,
}

impl Ranking {
    /// A post's worth: its tags' weights, less for one with very many tags, and a little for its score.
    pub fn worth(&self, slide: &Slide) -> f32 {
        let tags: Vec<&str> = slide.tags.split_whitespace().collect();
        let sum: f32 = tags.iter().filter_map(|t| self.weights.get(*t)).sum();
        sum / (tags.len().max(1) as f32).sqrt() + 0.3 * (1.0 + slide.score.max(0) as f32).log10()
    }
}

/// About how many posts e621 has, for how rare a tag is there.
const E621_POSTS: f64 = 5_000_000.0;
/// The For you page's candidates: the strongest tags e621 is asked about, 100 a request. Measured 30.11.2026: from 200
/// the search still had tags on most posts, and from 400 it found only a narrow part of the favorites.
const FOR_YOU_CANDIDATES: usize = 300;
/// The For you page's search: so many tags (with order:score and date:3days, within e621's 40)...
pub const FOR_YOU_TAGS: usize = 38;
/// ...and so many posts a page (e621's most), so the order has more than the most popular hundred to choose from.
const FOR_YOU_PAGE: usize = 320;
/// The taste a word of a saved search (keys 1–0) adds: about ten new favorites of an artist. Measured 30.11.2026 with
/// the search history too (10 a search, halving every 25): that narrowed the page to one kind, so it was left out.
const SAVED_TASTE: f32 = 30.0;
/// For you tries out one other tag of the favorites at a time (settings.json forYouTrial: its tag, the days it was
/// shown, and the tags liked and not): a favorite with it makes it liked (as much taste as a saved search's word), and
/// when it has been shown on TRIAL_DAYS days without one, it is not liked and not tried again (the user's idea).
pub const TRIAL_DAYS: usize = 3;
/// A tag on trial: so many of its best posts of the month...
const TRIAL_PAGE: usize = 8;
/// ...and so many posts on e621, so that the month has some and it isn't as common as most posts' tags.
const TRIAL_POSTS: std::ops::RangeInclusive<f64> = 1_000.0..=200_000.0;

/// Algorithms (24): the For you page from the favorites' taste, and the saved searches' words (SAVED_TASTE each).
/// e621 tells how many posts the strongest tags have
/// (tags.json; a tag e621 doesn't have is left out), and the search asks for the last three days' best
/// (`~a ~b … order:score date:3days`) of the tags the favorites have most often compared with e621 (taste per post).
/// A tag that most posts have would turn it into e621's overall best (measured 30.11.2026: 95 of 100). What you follow
/// on e621 comes too: the reading list's last three days, and a tag on trial (TRIAL_DAYS). The order weighs each tag
/// by its taste times how rare it is on e621, and a followed word or the tag on trial as much as the heaviest tag.
/// Answers with Msg::ForYou.
pub fn for_you(engine: &Engine, tx: Sender<Msg>, generation: u64, taste: Vec<(String, f32)>, skip: HashSet<(String, String)>, blacklist: HashSet<String>) {
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        let trial = engine.store.get("forYouTrial").filter(Value::is_object).unwrap_or_default();
        let (liked, disliked) = (listed(&trial, "liked"), listed(&trial, "disliked"));
        let saved = engine.store.get("quickSearches").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let taste = with_saved(taste, saved.iter().filter_map(|q| q["tags"].as_str()).flat_map(tag_words).chain(liked.iter().cloned()).collect());
        let ranked: Vec<(String, f32)> = taste.into_iter().filter(|(t, _)| !blacklist.contains(t) && !t.contains(':')).collect();
        let (strongest, rest) = ranked.split_at(ranked.len().min(FOR_YOU_CANDIDATES));
        // What could be tried out: the tags with no say otherwise, in two favorites or so at least.
        let rest: Vec<(String, f32)> = rest.iter().filter(|(t, w)| *w >= 2.0 && !liked.contains(t) && !disliked.contains(t)).cloned().collect();
        let strongest = strongest.to_vec();
        let mut counts: HashMap<String, f64> = HashMap::new();
        for chunk in strongest.chunks(100) {
            let list = urlencoding::encode(&chunk.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join(",")).into_owned();
            match super::downloads::e621_json(&engine, &format!("/tags.json?limit=320&search%5Bname%5D={list}")).await {
                Ok(tags) => counts.extend(tags.as_array().into_iter().flatten().filter_map(|t| Some((t["name"].as_str()?.to_string(), t["post_count"].as_f64()?)))),
                Err(e) => {
                    let _ = tx.send(Msg::Notice(format!("For you couldn't ask e621 about your tags ({e}).")));
                    return engine.wake();
                }
            }
        }
        let (mut queries, mut weights, tags) = for_you_plan(strongest, &counts);
        let follows: Vec<(String, Vec<Site>)> = reading_list(&engine.store).into_iter().filter(|(_, sites)| sites.contains(&Site::E621)).map(|(tags, _)| (tags, vec![Site::E621])).collect();
        let heaviest = weights.values().fold(0.0f32, |a, w| a.max(*w));
        weights.extend(follows.iter().filter(|(t, _)| !t.contains(char::is_whitespace)).map(|(t, _)| (t.clone(), heaviest)));
        queries.extend(Search::many_with(0, &follows, &engine.store, "date:3days").cursors.into_iter().filter_map(|c| c.query));
        let trying = match trial_tag(&trial, &chrono::Local::now().date_naive().to_string()) {
            Some(tag) => Some(tag),
            None => pick_trial(&engine, &rest).await,
        };
        weights.extend(trying.iter().map(|t| (t.clone(), heaviest)));
        let _ = tx.send(Msg::ForYou { generation, queries, ranking: Arc::new(Ranking { weights, skip }), tags, trial: trying });
        engine.wake();
    });
}

/// A tag to try out on For you: of 20 drawn at random by taste, the one the favorites have most often compared with
/// e621, among those with TRIAL_POSTS posts there. None when e621 can't be asked or none fits.
async fn pick_trial(engine: &Engine, rest: &[(String, f32)]) -> Option<String> {
    use rand::seq::SliceRandom;
    let drawn: Vec<&(String, f32)> = rest.choose_multiple_weighted(&mut rand::thread_rng(), 20, |t| t.1 as f64).ok()?.collect();
    let list = urlencoding::encode(&drawn.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(",")).into_owned();
    let tags = super::downloads::e621_json(engine, &format!("/tags.json?limit=320&search%5Bname%5D={list}")).await.ok()?;
    let posts: HashMap<&str, f64> = tags.as_array()?.iter().filter_map(|t| Some((t["name"].as_str()?, t["post_count"].as_f64()?))).collect();
    drawn.into_iter().filter_map(|(tag, taste)| posts.get(tag.as_str()).filter(|n| TRIAL_POSTS.contains(*n)).map(|n| (tag, *taste as f64 / n))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(tag, _)| tag.clone())
}

/// The names under `key` in forYouTrial.
fn listed(trial: &Value, key: &str) -> HashSet<String> {
    trial[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
}

fn push(trial: &mut Value, key: &str, item: &str) {
    match trial[key].as_array_mut() {
        Some(list) => list.push(Value::from(item)),
        None => trial[key] = serde_json::json!([item]),
    }
}

/// The tag on trial now, unless it has been shown on TRIAL_DAYS days before today.
pub fn trial_tag(trial: &Value, today: &str) -> Option<String> {
    let before = trial["days"].as_array().map_or(0, |days| days.iter().filter(|d| d.as_str() != Some(today)).count());
    trial["tag"].as_str().filter(|_| before < TRIAL_DAYS).map(String::from)
}

/// forYouTrial after For you was shown trying `tag` today: a tag that gave way without a favorite was not liked.
pub fn trial_shown(mut trial: Value, tag: Option<&str>, today: &str) -> Value {
    if !trial.is_object() {
        trial = serde_json::json!({});
    }
    if trial["tag"].as_str() != tag {
        if let Some(old) = trial["tag"].as_str().map(String::from) {
            push(&mut trial, "disliked", &old);
        }
        trial["tag"] = Value::from(tag);
        trial["days"] = serde_json::json!([]);
    }
    if tag.is_some() && !trial["days"].as_array().is_some_and(|days| days.iter().any(|d| d == today)) {
        push(&mut trial, "days", today);
    }
    trial
}

/// forYouTrial after a favorite with these tags, if the tag on trial is among them: liked, and another is tried next.
pub fn trial_faved(mut trial: Value, tags: &str) -> Option<Value> {
    let tag = trial["tag"].as_str().filter(|t| tags.split_whitespace().any(|x| x == *t))?.to_string();
    push(&mut trial, "liked", &tag);
    trial["tag"] = Value::Null;
    trial["days"] = serde_json::json!([]);
    Some(trial)
}

/// A search's words that are tags: no metatags, exclusions or wildcards; `~` (any of) doesn't matter here.
fn tag_words(text: &str) -> Vec<String> {
    text.split_whitespace().filter(|w| !w.starts_with('-') && !w.contains([':', '*'])).map(|w| w.trim_start_matches('~').to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// The taste with SAVED_TASTE more for each of the saved searches' words, most first again.
fn with_saved(taste: Vec<(String, f32)>, saved: HashSet<String>) -> Vec<(String, f32)> {
    if saved.is_empty() {
        return taste;
    }
    let mut all: HashMap<String, f32> = taste.into_iter().collect();
    for word in saved {
        *all.entry(word).or_default() += SAVED_TASTE;
    }
    let mut taste: Vec<(String, f32)> = all.into_iter().collect();
    taste.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    taste
}

/// Algorithms (24): what For you's search was made of: each tag e621 knows as (tag, taste, posts there), the most taste
/// per post first, so the search's tags come first.
pub type ForYouTags = Vec<(String, f32, f64)>;

/// The For you search (none without tags), the order's weights, and the tags it was made of, from the tags' taste
/// and their posts on e621.
fn for_you_plan(strongest: Vec<(String, f32)>, counts: &HashMap<String, f64>) -> (Vec<String>, HashMap<String, f32>, ForYouTags) {
    let mut tags: ForYouTags = strongest.into_iter().filter_map(|(tag, taste)| counts.get(&tag).filter(|c| **c > 0.0).map(|c| (tag, taste, *c))).collect();
    tags.sort_by(|a, b| (b.1 as f64 / b.2).total_cmp(&(a.1 as f64 / a.2)));
    let queries = tags.chunks(FOR_YOU_TAGS).take(1).map(|c| format!("{} order:score date:3days", c.iter().map(|(t, ..)| format!("~{t}")).collect::<Vec<_>>().join(" "))).collect();
    let weights = tags.iter().map(|(t, taste, c)| (t.clone(), taste * (E621_POSTS / c).ln().max(0.0) as f32)).collect();
    (queries, weights, tags)
}

/// Beta (43): a note on a post: where it is in the picture's own pixels (x, y, width, height) and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub rect: [f32; 4],
    pub text: String,
}

/// Beta (43): the post's notes (translations, text) from e621 or Danbooru, as Msg::Notes. None when they can't be
/// read; the next run asks again.
pub fn notes(engine: &Engine, tx: Sender<Msg>, slide: &Slide) {
    let base = match slide.site_id.as_str() {
        "E621" => "https://e621.net",
        "DANB" => "https://danbooru.donmai.us",
        _ => return,
    };
    let url = format!("{base}/notes.json?search%5Bpost_id%5D={}&search%5Bis_active%5D=true&limit=100", super::slide::id_text(&slide.id));
    let (engine, key) = (engine.clone(), slide.key());
    engine.rt.clone().spawn(async move {
        let notes = net::get_text(&engine.client, &engine.store, &url).await.map(|body| parse_notes(&body)).unwrap_or_default();
        let _ = tx.send(Msg::Notes { key, notes });
        engine.wake();
    });
}

fn parse_notes(body: &str) -> Vec<Note> {
    let list: Value = serde_json::from_str(body).unwrap_or_default();
    let number = |n: &Value, key: &str| n[key].as_f64().map(|v| v as f32);
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["is_active"] != false)
        .filter_map(|n| Some(Note { rect: [number(n, "x")?, number(n, "y")?, number(n, "width")?, number(n, "height")?], text: plain(n["body"].as_str()?) }))
        .collect()
}

/// A note's body as plain text: lines for <br> and </p>, no other tags, the usual entities.
fn plain(html: &str) -> String {
    let lined = Regex::new(r"(?i)<br\s*/?>|</p>").expect("line pattern").replace_all(html, "\n").into_owned();
    let text = Regex::new(r"<[^>]*>").expect("tag pattern").replace_all(&lined, "").into_owned();
    let text = text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ").replace("&amp;", "&");
    text.trim().to_string()
}

/// Beta (31): how many pages the saved pools have on e621 now, 100 pools a request. Read-only.
pub fn pool_counts(engine: &Engine, tx: Sender<Msg>, ids: Vec<u64>) {
    if engine.store.flag("offlineMode") || ids.is_empty() {
        return;
    }
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        let mut counts = HashMap::new();
        for chunk in ids.chunks(100) {
            let list = chunk.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            let Ok(pools) = super::downloads::e621_json(&engine, &format!("/pools.json?search%5Bid%5D={list}&limit=100")).await else { return };
            counts.extend(pools.as_array().into_iter().flatten().filter_map(|p| Some((p["id"].as_u64()?, p["post_count"].as_u64()? as usize))));
        }
        let _ = tx.send(Msg::PoolCounts(counts));
        engine.wake();
    });
}

/// Adds the pool to settings.json → savedPools (last, as the newest; once).
pub fn save_pool(store: &Arc<Store>, id: u64, name: &str, count: usize, cover: &str) {
    let mut pools: Vec<Value> = store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
    pools.retain(|p| p["id"].as_u64() != Some(id));
    pools.push(serde_json::json!({"id": id, "name": name, "count": count, "cover": cover}));
    store.data.lock().unwrap().insert("savedPools".into(), Value::Array(pools));
    store.save();
}

/// The saved pools in the order chosen (poolsSort): newest saved first, by name or most pages first.
pub fn saved_pools(store: &Store) -> Vec<Value> {
    let mut pools: Vec<Value> = store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
    match store.string("poolsSort").as_deref() {
        Some("name") => pools.sort_by_cached_key(|p| p["name"].as_str().unwrap_or("").to_lowercase()),
        Some("pages") => pools.sort_by_key(|p| std::cmp::Reverse(p["count"].as_u64().unwrap_or(0))),
        _ => pools.reverse(),
    }
    pools
}

/// Find pools in favorites: the e621 pools that the e621 favorites (`favorites`, post ids) are in and that
/// aren't in `saved`. Read-only on e621; the window adds them (Msg::Pools).
pub fn find_pools(engine: &Engine, tx: Sender<Msg>, favorites: Vec<String>, saved: Vec<u64>) {
    if engine.store.flag("offlineMode") {
        let _ = tx.send(Msg::Notice("Offline mode is on.".into()));
        return;
    }
    if favorites.is_empty() {
        let _ = tx.send(Msg::Notice("There are no e621 favorites to look in.".into()));
        return;
    }
    // At once, so the button is off before the first answer.
    let _ = tx.send(Msg::Progress("Checking favorites…".into()));
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        let text = match pools_of(&engine, &tx, &favorites, &saved).await {
            Ok((found, pools)) => {
                let text = format!("Checked {} e621 favorites: {found} pools, {} new.", favorites.len(), pools.len());
                let _ = tx.send(Msg::Pools(pools));
                text
            }
            Err(e) => format!("Finding pools failed: {e}"),
        };
        let _ = tx.send(Msg::Notice(text));
        let _ = tx.send(Msg::Progress(String::new()));
        engine.wake();
    });
}

/// The posts 100 at a time (their "pools"), then the new pools' names and first pages (the covers).
async fn pools_of(engine: &Engine, tx: &Sender<Msg>, favorites: &[String], saved: &[u64]) -> Result<(usize, Vec<Value>), String> {
    use super::downloads::e621_json;
    let say = |text: String| {
        let _ = tx.send(Msg::Progress(text));
        engine.wake();
    };
    let posts = |ids: &[String]| format!("/posts.json?limit=100&tags=id:{}", ids.join(","));
    let mut found = std::collections::BTreeSet::new();
    let mut checked = 0;
    for ids in favorites.chunks(100) {
        let data = e621_json(engine, &posts(ids)).await?;
        for post in data["posts"].as_array().into_iter().flatten() {
            found.extend(post["pools"].as_array().into_iter().flatten().filter_map(Value::as_u64));
        }
        checked += ids.len();
        say(format!("Checking favorites: {checked} / {} · {} pools", favorites.len(), found.len()));
    }
    let new: Vec<String> = found.iter().filter(|id| !saved.contains(id)).map(u64::to_string).collect();
    // (pool, its first page)
    let mut pools: Vec<(Value, Option<u64>)> = vec![];
    for ids in new.chunks(100) {
        say(format!("Getting pool names: {} / {}", pools.len(), new.len()));
        let data = e621_json(engine, &format!("/pools.json?limit=100&search%5Bid%5D={}", ids.join(","))).await?;
        for pool in data.as_array().into_iter().flatten() {
            let name = pool["name"].as_str().unwrap_or("pool").replace('_', " ");
            pools.push((serde_json::json!({"id": pool["id"], "name": name, "count": pool["post_count"], "cover": ""}), pool["post_ids"][0].as_u64()));
        }
    }
    let firsts: Vec<String> = pools.iter().filter_map(|(_, first)| first.map(|id| id.to_string())).collect();
    for ids in firsts.chunks(100) {
        say("Getting covers…".into());
        let data = e621_json(engine, &posts(ids)).await?;
        for post in data["posts"].as_array().into_iter().flatten() {
            if let Some(url) = post["preview"]["url"].as_str() {
                for (pool, _) in pools.iter_mut().filter(|(_, first)| *first == post["id"].as_u64()) {
                    pool["cover"] = Value::from(url);
                }
            }
        }
    }
    let mut pools: Vec<Value> = pools.into_iter().map(|(pool, _)| pool).collect();
    pools.sort_by_key(|p| p["name"].as_str().unwrap_or("").to_lowercase());
    Ok((found.len(), pools))
}

fn parse_pool(body: &str) -> Option<Pool> {
    let v: Value = serde_json::from_str(body).ok()?;
    Some(Pool {
        id: v.get("id")?.as_u64()?,
        name: v.get("name")?.as_str()?.replace('_', " "),
        post_ids: v.get("post_ids")?.as_array()?.iter().filter_map(Value::as_u64).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide(md5: &str, date: &str, score: i64) -> Slide {
        Slide { md5: md5.into(), date: date.into(), score, ..Default::default() }
    }

    #[test]
    fn reading_list_is_evened_out() {
        let posts: Vec<Slide> = ["a1", "a2", "a3", "b1", "c1"].iter().map(|id| Slide { site_id: "S".into(), id: Value::from(*id), ..Default::default() }).collect();
        let owners = posts.iter().map(|s| (s.key(), id_owner(s))).collect();
        let order: Vec<String> = spread(posts, &owners).iter().map(|s| s.id.as_str().unwrap_or("").to_string()).collect();
        assert_eq!(order, ["a1", "b1", "c1", "a2", "a3"]);
    }

    #[test]
    fn for_you_searches_what_the_favorites_have_more_often_than_e621() {
        // In most favorites but in most posts too, against in fewer favorites but rare; e621 doesn't know the third.
        let taste = vec![("common".to_string(), 312.0), ("rare".to_string(), 84.0), ("nonesuch".to_string(), 50.0)];
        let counts = HashMap::from([("common".to_string(), 2_090_810.0), ("rare".to_string(), 23_155.0)]);
        let (queries, weights, tags) = for_you_plan(taste, &counts);
        assert_eq!(queries, ["~rare ~common order:score date:3days"]);
        assert_eq!(weights.len(), 2);
        assert_eq!(tags.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["rare", "common"]);
        // One search of FOR_YOU_TAGS tags at most, the rarest first; none without tags.
        let taste: Vec<(String, f32)> = (0..50).map(|i| (format!("t{i}"), 1.0)).collect();
        let counts: HashMap<String, f64> = (0..50).map(|i| (format!("t{i}"), 100.0 + i as f64)).collect();
        let (queries, ..) = for_you_plan(taste, &counts);
        assert_eq!(queries.len(), 1);
        assert!(queries[0].starts_with("~t0 ~t1 "));
        assert_eq!(queries[0].split(' ').count(), FOR_YOU_TAGS + 2);
        assert!(for_you_plan(vec![], &counts).0.is_empty());
        // A saved search's tag words add to the taste, once each, and the strongest come first again.
        let saved: HashSet<String> = ["~B c -d rating:e g* c", "rare"].iter().flat_map(|q| tag_words(q)).collect();
        assert_eq!(saved, HashSet::from(["b".to_string(), "c".to_string(), "rare".to_string()]));
        let taste = with_saved(vec![("a".to_string(), 50.0), ("b".to_string(), 40.0)], saved);
        assert_eq!(taste[0], ("b".to_string(), 40.0 + SAVED_TASTE));
        assert_eq!(taste.len(), 4);
    }

    #[test]
    fn a_tag_on_trial_is_liked_with_a_favorite_or_left_after_three_days() {
        let mut trial = trial_shown(Value::Null, Some("a"), "2026-12-01");
        trial = trial_shown(trial, Some("a"), "2026-12-01");
        trial = trial_shown(trial, Some("a"), "2026-12-02");
        trial = trial_shown(trial, Some("a"), "2026-12-03");
        assert_eq!(trial_tag(&trial, "2026-12-03").as_deref(), Some("a"));
        // Shown on three days before today: another one, and this one wasn't liked.
        assert_eq!(trial_tag(&trial, "2026-12-04"), None);
        trial = trial_shown(trial, Some("b"), "2026-12-04");
        assert_eq!(listed(&trial, "disliked"), HashSet::from(["a".to_string()]));
        assert!(trial_faved(trial.clone(), "x y").is_none());
        let trial = trial_faved(trial, "x b y").expect("b is on trial");
        assert_eq!(listed(&trial, "liked"), HashSet::from(["b".to_string()]));
        assert_eq!(trial_tag(&trial, "2026-12-04"), None);
    }

    fn id_owner(s: &Slide) -> String {
        s.id.as_str().unwrap_or("")[..1].to_string()
    }

    #[test]
    fn sort_terms() {
        assert_eq!(sort_method("cat order:score_asc"), Sort::ScoreAsc);
        assert_eq!(sort_method("cat sort:score"), Sort::ScoreDesc);
        assert_eq!(sort_method("cat ORDER:id"), Sort::OldestFirst);
        assert_eq!(sort_method("cat"), Sort::NewestFirst);
    }

    #[test]
    fn sorts_by_date_and_score() {
        let mut list = vec![slide("a", "2024-01-01T00:00:00Z", 1), slide("b", "2024-03-01T00:00:00Z", 9), slide("c", "2024-02-01T00:00:00Z", 5)];
        sort_slides(&mut list, Sort::NewestFirst);
        assert_eq!(list.iter().map(|s| s.md5.as_str()).collect::<String>(), "bca");
        sort_slides(&mut list, Sort::ScoreAsc);
        assert_eq!(list.iter().map(|s| s.md5.as_str()).collect::<String>(), "acb");
        // Hot: five days younger weighs as much as ten times the score.
        let mut hot = vec![slide("old", "2024-03-01T00:00:00Z", 1000), slide("new", "2024-03-06T00:00:00Z", 101), slide("newer", "2024-03-06T00:00:00Z", 99)];
        sort_slides(&mut hot, Sort::Hot);
        assert_eq!(hot.iter().map(|s| s.md5.as_str()).collect::<Vec<_>>(), ["new", "old", "newer"]);
    }

    #[test]
    fn reading_list_cursors() {
        // Both binaries run this test: start from an empty folder, not from what the other one left there.
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join("msg-native-reading"));
        let store = Store::load(std::env::temp_dir().join("msg-native-reading"), std::env::temp_dir().join("msg-native-reading-legacy")).unwrap();
        let list = serde_json::json!([{"tags": "a", "sites": ["E621", "SAFE"]}, {"tags": "b", "sites": ["E621"]}, {"tags": "c"}]);
        store.data.lock().unwrap().insert("readingList".into(), list);
        let search = Search::many(1, &reading_list(&store), &store);
        let cursors: Vec<(Site, &str)> = search.cursors.iter().map(|c| (c.site, c.query.as_deref().unwrap_or(""))).collect();
        assert_eq!(cursors, [(Site::Safebooru, "a"), (Site::E621, "~a ~b")]);
        let post = Slide { tags: "cat B".into(), ..Default::default() };
        assert_eq!((owner("~a ~b", &post), owner("b -x", &post)), ("b".to_string(), "b -x".to_string()));
        let many: Vec<(String, Vec<Site>)> = (0..41).map(|n| (format!("t{n}"), vec![Site::E621])).chain([("x y".into(), vec![Site::E621])]).collect();
        let words: Vec<usize> = Search::many(1, &many, &store).cursors.iter().map(|c| c.query.as_deref().unwrap_or("").split(' ').count()).collect();
        assert_eq!(words, [2, 40, 1]);
        // Hottest from follows (algorithms 25): the order and age after each, within e621's 40 words.
        let hot: Vec<String> = Search::many_with(1, &many, &store, "order:score hot:week").cursors.iter().filter_map(|c| c.query.clone()).collect();
        assert!(hot.iter().all(|q| q.ends_with(" order:score hot:week") && q.split(' ').count() <= 40), "{hot:?}");
        assert_eq!(owner("~a ~b order:score hot:week", &post), "b");
        // Only a change in what it reads makes it another search.
        assert!(search.same_as(&Search::many(2, &reading_list(&store), &store)));
        // A paused one (beta) is listed but not read.
        let paused = serde_json::json!([{"tags": "a", "sites": ["E621"], "paused": true}, {"tags": "b", "sites": ["E621"]}]);
        store.data.lock().unwrap().insert("readingList".into(), paused);
        assert_eq!((following(&store).len(), reading_list(&store)), (2, vec![("b".to_string(), vec![Site::E621])]));
        store.data.lock().unwrap().insert("readingList".into(), serde_json::json!([{"tags": "a", "sites": ["E621"]}]));
        assert!(!search.same_as(&Search::many(1, &reading_list(&store), &store)));
        let plain = Search::new(1, "x", vec![Site::E621], &store);
        assert!(plain.same_as(&Search::new(1, "x", vec![Site::E621], &store)));
        store.data.lock().unwrap().insert("blacklist".into(), serde_json::json!("y"));
        assert!(!plain.same_as(&Search::new(1, "x", vec![Site::E621], &store)));
    }

    #[test]
    fn pool_json() {
        let pool = parse_pool(r#"{"id":5,"name":"a_b","post_ids":[3,1,2]}"#).unwrap();
        assert_eq!((pool.name.as_str(), pool.post_ids), ("a b", vec![3, 1, 2]));
    }

    #[test]
    fn saved_pools_order() {
        let store = Store::load(std::env::temp_dir().join("msg-native-pools"), std::env::temp_dir().join("msg-native-pools-legacy")).unwrap();
        let pools = serde_json::json!([{"id": 1, "name": "b", "count": 9}, {"id": 2, "name": "A", "count": 5}, {"id": 3, "name": "c", "count": 7}]);
        store.data.lock().unwrap().insert("savedPools".into(), pools);
        let order = |sort: &str| {
            store.data.lock().unwrap().insert("poolsSort".into(), Value::from(sort));
            saved_pools(&store).iter().filter_map(|p| p["id"].as_u64()).collect::<Vec<_>>()
        };
        assert_eq!(order("added"), [3, 2, 1]);
        assert_eq!(order("name"), [2, 1, 3]);
        assert_eq!(order("pages"), [1, 3, 2]);
    }

    #[test]
    fn notes_as_boxes_and_plain_text() {
        let body = r#"[{"x":118,"y":829,"width":73,"height":25,"is_active":true,"body":"<i>fidget</i><br>Tom &amp; Jerry"},
            {"x":1,"y":2,"width":3,"height":4,"is_active":false,"body":"old"}, {"x":5,"body":"no size"}]"#;
        assert_eq!(parse_notes(body), [Note { rect: [118.0, 829.0, 73.0, 25.0], text: "fidget\nTom & Jerry".into() }]);
        assert!(parse_notes("{}").is_empty());
    }

    #[test]
    fn names_in_a_pasted_list() {
        let text = "Wolf, fox  kitsune\nfox\n\"dragon\"\nhttps://e621.net/posts?tags=wolf+solo\nhttps://e621.net/artists/show_or_new?name=Some_Artist\nhttps://example.com/x\nzebra|0|2024-01-01";
        assert_eq!(follow_names(text), ["wolf", "fox", "kitsune", "dragon", "wolf solo", "some_artist", "zebra"]);
    }
}
