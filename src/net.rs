// The internet side. The rules: an honest User-Agent, the Referer
// each site's image server expects, only http(s), and never the request URL in an error (Rule34's holds the API key).
use crate::store::Store;
use reqwest::{header, Client, Url};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

// e621 asks for one, and Cloudflare (Danbooru) turns away a browser's User-Agent that doesn't come with a browser's TLS handshake.
pub const USER_AGENT: &str = concat!("MSG/", env!("CARGO_PKG_VERSION"), " (booru slideshow)");

/// Beta (103): the HTTP proxy everything goes through, mpv's videos too; read once, when MSG starts.
pub static PROXY: OnceLock<String> = OnceLock::new();

pub fn client() -> Client {
    let mut builder = Client::builder().user_agent(USER_AGENT).connect_timeout(Duration::from_secs(15));
    if let Some(proxy) = PROXY.get().cloned() {
        builder = builder.proxy(reqwest::Proxy::custom(move |url| (!local(url)).then(|| proxy.clone())));
    }
    builder.build().expect("http client")
}

/// This computer or the home network (Hydrus, say), which a proxy outside couldn't reach: always straight there.
fn local(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
        Err(_) => host == "localhost" || !host.contains('.'),
    }
}

/// Beta (103): the proxy for mpv when it plays `url` ("" for none).
pub fn proxy_for(url: &str) -> &'static str {
    PROXY.get().filter(|_| web_url(url).is_some_and(|u| !local(&u))).map_or("", String::as_str)
}

pub fn web_url(url: &str) -> Option<Url> {
    Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https"))
}

/// Where a request or link really goes: e621 as e926 (beta 95), then another address for a site (beta 104).
pub fn rewrite(store: &Store, mut url: Url) -> Url {
    // Beta (95): e621's pages and API as e926, its safe-only twin (same API, accounts and favorites).
    if url.host_str() == Some("e621.net") && store.flag("betaE926") {
        let _ = url.set_host(Some("e926.net"));
    }
    if store.flag("betaMirrors") {
        url = mirrored(&store.string("siteMirrors").unwrap_or_default(), url);
    }
    url
}

/// Beta (104): another address for a site that can't be reached at its own, a line `from = to` (hosts or links).
/// The e621 login goes only to e621's own hosts (get), so not to another address.
fn mirrored(lines: &str, mut url: Url) -> Url {
    let base = |s: &str| {
        let s = s.trim();
        web_url(&if s.contains("://") { s.to_string() } else { format!("https://{s}") })
    };
    let to = lines.lines().filter_map(|l| l.split_once('=')).find(|(from, _)| base(from).is_some_and(|f| f.host_str() == url.host_str())).and_then(|(_, to)| base(to));
    if let Some(to) = to {
        let _ = url.set_scheme(to.scheme());
        let _ = url.set_host(to.host_str());
        let _ = url.set_port(to.port());
    }
    url
}

pub fn referer_for(url: &Url) -> Option<&'static str> {
    let host = url.host_str()?;
    if host.ends_with("e621.net") {
        Some("https://e621.net/")
    } else if host.ends_with("gelbooru.com") {
        Some("https://gelbooru.com")
    } else if host.ends_with("rule34.xxx") {
        Some("https://rule34.xxx/")
    } else if host.ends_with("realbooru.com") {
        Some("https://realbooru.com/")
    } else if host.ends_with("metapix.net") {
        // Inkbunny's files (beta 101) turn away a request without it.
        Some("https://inkbunny.net/")
    } else {
        None
    }
}

/// How far apart a site's API requests go: the fastest each site allows (checked 11.11.2026). Danbooru doesn't
/// limit reads (10 a second is what others report), e621's hard limit is 2 a second, Rule34 allows 60 a minute per
/// key. The rest give no number: half a second, which has been fine.
fn gap(host: &str) -> Duration {
    if host == "danbooru.donmai.us" {
        Duration::from_millis(100)
    } else if host.ends_with("rule34.xxx") {
        Duration::from_secs(1)
    } else if host == "wallhaven.cc" {
        // 45 a minute (beta 100).
        Duration::from_millis(1400)
    } else {
        Duration::from_millis(500)
    }
}

/// When a site says it is busy or that we ask too often (421 Moebooru, 429, 503), or Cloudflare asks for a browser
/// check (CHALLENGE), it gets nothing for this long.
const HOLD_BACK: Duration = Duration::from_secs(30);

// Each site's next free turn.
static NEXT: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

// How many requests that aren't in the background wait for each site.
static WAITING: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

tokio::task_local! {
    /// Requests made inside `BACKGROUND.scope((), …)` (the cards' covers) go only when no other request waits for the site.
    pub static BACKGROUND: ();
}

/// Takes `host`'s turn if it is free now; otherwise how long until it is. A turn is taken only when a request
/// goes, so a request that is cancelled while waiting doesn't use one up.
fn take(next: &mut HashMap<String, Instant>, host: &str, now: Instant) -> Option<Duration> {
    match next.get(host) {
        Some(t) if *t > now => Some(*t - now),
        _ => {
            next.insert(host.to_string(), now + gap(host));
            None
        }
    }
}

struct Waiting(String);

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(n) = WAITING.lock().unwrap().get_mut(&self.0) {
            *n -= 1;
        }
    }
}

/// Waits for the site's turn. Every API request comes through here, so the features together stay under the limit.
/// Pictures don't: they are a few at once (media.rs, downloads.rs).
pub async fn turn(url: &str) {
    let Some(host) = web_url(url).and_then(|u| u.host_str().map(String::from)) else { return };
    let background = BACKGROUND.try_with(|_| ()).is_ok();
    let _waiting = (!background).then(|| {
        *WAITING.lock().unwrap().entry(host.clone()).or_default() += 1;
        Waiting(host.clone())
    });
    loop {
        let wait = if background && WAITING.lock().unwrap().get(&host).is_some_and(|n| *n > 0) {
            Some(gap(&host))
        } else {
            take(&mut NEXT.lock().unwrap(), &host, Instant::now())
        };
        match wait {
            Some(wait) => tokio::time::sleep(wait).await,
            None => return,
        }
    }
}

fn hold_back(next: &mut HashMap<String, Instant>, host: &str, now: Instant) {
    let until = now + HOLD_BACK;
    next.entry(host.to_string()).and_modify(|t| *t = (*t).max(until)).or_insert(until);
}

fn describe(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "timeout".into()
    } else if e.is_connect() {
        "connection failed".into()
    } else {
        "network error".into()
    }
}

/// The error when Cloudflare's protection (e621, Danbooru) takes a request for a bot and sends its challenge page
/// instead of an answer. MSG can't pass one, so it says so, instead of "HTTP 403".
pub const CHALLENGE: &str = "Cloudflare took the request for a bot and asked for a browser check, which MSG can't pass. Try again in a while";

/// Cloudflare marks its challenge pages with this header, whatever their status (403, 503).
pub fn is_challenge(headers: &header::HeaderMap) -> bool {
    headers.get("cf-mitigated").is_some_and(|v| v == "challenge")
}

/// A GET with the site's Referer. Fails with "offline" in offline mode.
pub async fn get(client: &Client, store: &Store, url: &str, timeout: Duration) -> Result<reqwest::Response, String> {
    if store.flag("offlineMode") {
        return Err("offline".into());
    }
    let url = rewrite(store, web_url(url).ok_or("Not a web address")?);
    let mut request = client.get(url.clone()).timeout(timeout);
    if let Some(referer) = referer_for(&url) {
        request = request.header(header::REFERER, referer);
    }
    // e621's login as basic auth: reqwest drops the header on a redirect to another host, unlike a key in the address.
    if matches!(url.host_str(), Some("e621.net" | "e926.net")) {
        if let (Some(login), Some(key)) = (store.string("e621Login"), store.string("e621ApiKey")) {
            request = request.basic_auth(login, Some(key));
        }
    }
    let mut _in_use = None;
    if let Some(key) = super::hydrus::key_for(store, url.as_str()) {
        request = request.header(super::hydrus::KEY_HEADER, key);
        // What the window asks of Hydrus goes before sending the favorites (hydrus::send_all, in the background).
        if BACKGROUND.try_with(|_| ()).is_err() {
            _in_use = Some(super::hydrus::InUse::new());
        }
    }
    let response = request.send().await.map_err(describe)?;
    let status = response.status();
    if !status.is_success() {
        let challenge = is_challenge(response.headers());
        if challenge || matches!(status.as_u16(), 421 | 429 | 503) {
            if let Some(host) = url.host_str() {
                hold_back(&mut NEXT.lock().unwrap(), host, Instant::now());
            }
        }
        return Err(if challenge { CHALLENGE.into() } else { format!("HTTP {}", status.as_u16()) });
    }
    Ok(response)
}

/// An API request, in the site's turn.
pub async fn get_text(client: &Client, store: &Store, url: &str) -> Result<String, String> {
    turn(url).await;
    get(client, store, url, Duration::from_secs(30)).await?.text().await.map_err(describe)
}

/// The biggest picture read into memory.
const MAX_PICTURE: u64 = 200 << 20;

pub async fn get_bytes(client: &Client, store: &Store, url: &str) -> Result<Vec<u8>, String> {
    read_at_most(get(client, store, url, Duration::from_secs(60)).await?, MAX_PICTURE).await
}

/// The body, unless it is bigger than `max` bytes (by its Content-Length or by what comes).
pub async fn read_at_most(mut response: reqwest::Response, max: u64) -> Result<Vec<u8>, String> {
    if response.content_length().is_some_and(|size| size > max) {
        return Err("too big".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(describe)? {
        if body.len() as u64 + chunk.len() as u64 > max {
            return Err("too big".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_are_a_gap_apart_per_site() {
        let (mut next, now) = (HashMap::new(), Instant::now());
        let half = Duration::from_millis(500);
        assert_eq!(take(&mut next, "e621.net", now), None);
        assert_eq!(take(&mut next, "e621.net", now), Some(half));
        // Waiting doesn't take the turn: whoever asks when it is free gets it.
        assert_eq!(take(&mut next, "e621.net", now), Some(half));
        assert_eq!(take(&mut next, "e621.net", now + half), None);
        assert_eq!(take(&mut next, "e621.net", now + Duration::from_secs(5)), None);
        // Another site doesn't wait for e621.
        assert_eq!(take(&mut next, "api.rule34.xxx", now), None);
        assert_eq!(take(&mut next, "api.rule34.xxx", now), Some(Duration::from_secs(1)));
        assert_eq!(take(&mut next, "danbooru.donmai.us", now), None);
        assert_eq!(take(&mut next, "danbooru.donmai.us", now), Some(Duration::from_millis(100)));
        // A "too many" answer holds the site back, and a hold doesn't shorten a later turn.
        hold_back(&mut next, "yande.re", now);
        assert_eq!(take(&mut next, "yande.re", now), Some(HOLD_BACK));
        assert_eq!(take(&mut next, "yande.re", now + HOLD_BACK), None);
        hold_back(&mut next, "yande.re", now);
        assert_eq!(take(&mut next, "yande.re", now), Some(HOLD_BACK + half));
    }

    #[test]
    fn the_home_network_goes_past_the_proxy() {
        let local = |u: &str| local(&Url::parse(u).unwrap());
        assert!(local("http://192.168.1.10:45869/get_files") && local("http://localhost:45869/") && local("http://[::1]/") && local("http://homeserver:45869/"));
        assert!(!local("https://e621.net/posts.json") && !local("https://8.8.8.8/"));
    }

    #[test]
    fn another_address_for_a_site() {
        let lines = "  e621.net = e621.example.org\nstatic1.e621.net = http://127.0.0.1:8080/\nnot a line";
        let at = |u: &str| mirrored(lines, Url::parse(u).unwrap()).to_string();
        assert_eq!(at("https://e621.net/posts.json?tags=fox"), "https://e621.example.org/posts.json?tags=fox");
        assert_eq!(at("https://static1.e621.net/data/aa/bb/x.jpg"), "http://127.0.0.1:8080/data/aa/bb/x.jpg");
        assert_eq!(at("https://danbooru.donmai.us/posts.json"), "https://danbooru.donmai.us/posts.json");
    }

    #[test]
    fn a_cloudflare_check_is_named_and_holds_the_site_back() {
        use std::io::{Read, Write};
        // A site that answers with Cloudflare's challenge page.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\ncf-mitigated: challenge\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        });
        let store = Store::load(std::env::temp_dir().join("msg-native-net"), std::env::temp_dir().join("msg-native-net-legacy")).unwrap();
        let answer = tokio::runtime::Runtime::new().unwrap().block_on(get(&client(), &store, &format!("http://127.0.0.1:{port}/"), Duration::from_secs(5)));
        assert_eq!(answer.err().as_deref(), Some(CHALLENGE));
        assert!(take(&mut NEXT.lock().unwrap(), "127.0.0.1", Instant::now()).is_some());
    }
}
