// Downloads: one file (the button, L), many files (Download all favorites) and the background job that keeps
// offline copies of the favorites and the saved pools. Ported from src/downloads.rs.
use super::files::{clean_file_name, download_path, list_local_media, safe_file_name};
use super::net;
use super::session::{Engine, Msg};
use super::slide::Slide;
use crate::store::Store;
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio::io::AsyncWriteExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc::Sender, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::time::sleep;

#[derive(PartialEq)]
enum Outcome {
    Downloaded,
    Skipped,
}

/// Saves `url` to `path` (through `path.part`, so a stopped download never looks finished). Files already
/// there are skipped, so a rerun resumes.
async fn download_file(engine: &Engine, url: &str, path: &Path) -> Result<Outcome, String> {
    if std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(Outcome::Skipped);
    }
    // Beta (91): bytes a second for all the downloads together. The time limit is for the whole file, so a limited
    // one gets a day.
    let rate = (engine.store.flag("betaSpeedLimit") && engine.store.number("downloadLimitKB") > 0.0).then(|| engine.store.number("downloadLimitKB") * 1024.0);
    let mut response = net::get(&engine.client, &engine.store, url, Duration::from_secs(if rate.is_some() { 86400 } else { 600 })).await?;
    let part = PathBuf::from(format!("{}.part", path.to_string_lossy()));
    // tokio's file, so a slow disk doesn't hold up one of the four threads every other request needs.
    let mut file = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
    while let Some(chunk) = response.chunk().await.map_err(|_| "network error".to_string())? {
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        if let Some(rate) = rate {
            static FREE_AT: Mutex<Option<Instant>> = Mutex::new(None);
            let wait = book(&mut FREE_AT.lock().unwrap(), Instant::now(), chunk.len(), rate);
            sleep(wait).await;
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    tokio::fs::rename(&part, path).await.map_err(|e| e.to_string())
        .map(|_| Outcome::Downloaded)
}

/// Beta (91): the downloads share one clock: a piece books the time it takes at `rate` (bytes a second) after the
/// pieces before it, and waits until then. A pause saves up nothing.
fn book(free_at: &mut Option<Instant>, now: Instant, bytes: usize, rate: f64) -> Duration {
    let end = free_at.filter(|t| *t > now).unwrap_or(now) + Duration::from_secs_f64(bytes as f64 / rate);
    *free_at = Some(end);
    end - now
}

/// The post's tags beside the file, one a line (`a.jpg` → `a.jpg.txt`, the sidecar Hydrus imports), so a
/// downloaded picture keeps its tags in Your folders and elsewhere. One already there is left as it is.
fn write_tags(path: &Path, tags: &str) {
    let sidecar = tags_file(path);
    if tags.trim().is_empty() || sidecar.exists() {
        return;
    }
    let lines: Vec<&str> = tags.split_whitespace().collect();
    let _ = std::fs::write(sidecar, lines.join("\r\n") + "\r\n");
}

/// The tags beside a downloaded file, and (beta 89) in it.
fn keep_tags(store: &Store, path: &Path, tags: &str) {
    write_tags(path, tags);
    let words: Vec<&str> = tags.split_whitespace().collect();
    if store.flag("betaXmp") && !words.is_empty() {
        if let Some(with) = std::fs::read(path).ok().and_then(|bytes| with_xmp(&bytes, &xmp_packet(&words))) {
            let part = PathBuf::from(format!("{}.xmp-part", path.to_string_lossy()));
            if std::fs::write(&part, with).is_ok() {
                let _ = std::fs::rename(&part, path);
            }
        }
    }
}

/// Beta (89): the tags as XMP's dc:subject, which Explorer and photo programs show as the picture's tags.
fn xmp_packet(tags: &[&str]) -> String {
    let items: String = tags.iter().map(|t| format!("<rdf:li>{}</rdf:li>", t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))).collect();
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:subject><rdf:Bag>{items}</rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    )
}

/// Beta (89): a JPEG or PNG with the packet in it: in JPEG an APP1 segment after the first APP0/APP1 ones, in PNG
/// an iTXt chunk after IHDR. None for other files, one that has XMP already, or a packet too long for JPEG.
fn with_xmp(bytes: &[u8], packet: &str) -> Option<Vec<u8>> {
    const JPEG_XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    const PNG_XMP: &[u8] = b"XML:com.adobe.xmp";
    let (at, insert) = if bytes.starts_with(&[0xFF, 0xD8]) {
        let length = 2 + JPEG_XMP.len() + packet.len();
        if bytes.windows(JPEG_XMP.len()).any(|w| w == JPEG_XMP) || length > 0xFFFF {
            return None;
        }
        let mut at = 2;
        while bytes.get(at) == Some(&0xFF) && matches!(bytes.get(at + 1), Some(0xE0 | 0xE1)) {
            at += 2 + u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]) as usize;
        }
        (at, [&[0xFF, 0xE1], &(length as u16).to_be_bytes()[..], JPEG_XMP, packet.as_bytes()].concat())
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.windows(PNG_XMP.len()).any(|w| w == PNG_XMP) {
            return None;
        }
        // Keyword, then no compression, no language and no translated keyword.
        let typed = [&b"iTXt"[..], PNG_XMP, b"\0\0\0\0\0", packet.as_bytes()].concat();
        let ihdr_end = 8 + 12 + u32::from_be_bytes(bytes.get(8..12)?.try_into().ok()?) as usize;
        (ihdr_end, [&((typed.len() - 4) as u32).to_be_bytes()[..], &typed, &crc32(&typed).to_be_bytes()].concat())
    } else {
        return None;
    };
    Some([bytes.get(..at)?, &insert, &bytes[at..]].concat())
}

/// Beta (90): the pool's pictures (gifs too, not videos) by the pool's order, read as the slideshow reads them (100
/// a request, through the filters), then zipped.
async fn cbz(engine: &Engine, tx: &Sender<Msg>, id: u64) -> Result<String, String> {
    use super::sites::{self, Site};
    let pool = net::get_text(&engine.client, &engine.store, &sites::pool_url(id)).await.ok().and_then(|body| super::session::parse_pool(&body)).ok_or("The pool couldn't be read.")?;
    let cfg = super::session::config(&engine.store);
    let mut files = HashMap::new();
    for ids in pool.post_ids.chunks(100) {
        let list: Vec<String> = ids.iter().map(u64::to_string).collect();
        let body = net::get_text(&engine.client, &engine.store, &format!("{}/posts.json?tags=id:{}&limit=100", Site::E621.url(), list.join(","))).await?;
        files.extend(sites::parse(&cfg, Site::E621, &body)?.0.into_iter().filter_map(|s| Some((s.id.as_u64()?, s.file_url))));
    }
    let pages: Vec<&String> = pool.post_ids.iter().filter_map(|id| files.get(id)).filter(|u| matches!(super::slide::MediaType::from_path(u), super::slide::MediaType::Image | super::slide::MediaType::Gif)).collect();
    let name = format!("{}.cbz", clean_file_name(&pool.name));
    if pages.is_empty() {
        return Err(format!("Nothing of {name} could be saved: the filters hid it all, or it is all videos."));
    }
    let target = download_path(&engine.store, &format!("downloads/{name}"))?;
    let parts = PathBuf::from(format!("{}-pages", target.to_string_lossy()));
    std::fs::create_dir_all(&parts).map_err(|e| e.to_string())?;
    let mut done = vec![];
    for (n, url) in pages.iter().enumerate() {
        let ending = url.split(['?', '#']).next().and_then(|u| u.rsplit_once('.')).map_or("jpg", |(_, e)| e);
        let file = parts.join(format!("{:04}.{}", n + 1, ending.to_lowercase()));
        download_file(engine, url, &file).await.map_err(|e| format!("Saving {name} stopped at page {} ({e}). Try again to go on.", n + 1))?;
        done.push(file);
        if (n + 1) % 10 == 0 {
            Downloader::say(engine, tx, format!("Saving {name}: {} / {}", n + 1, pages.len()));
        }
    }
    write_zip(&target, &done)?;
    let _ = std::fs::remove_dir_all(&parts);
    Ok(format!("Saved {name} ({} pages)", done.len()))
}

/// Beta (90): `files` in a ZIP as they are (pictures don't shrink), each by its file name: what a CBZ is. Through
/// `.part`, so a stopped one never looks finished.
fn write_zip(target: &Path, files: &[PathBuf]) -> Result<(), String> {
    use std::io::Write;
    let too_big = |_| "too big for a CBZ (4 GB)".to_string();
    let part = PathBuf::from(format!("{}.part", target.to_string_lossy()));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
    let (mut central, mut offset) = (vec![], 0u64);
    for file in files {
        let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let size = u32::try_from(bytes.len()).map_err(too_big)?;
        // Both headers' common part: version 2.0, no flags, stored, 1.1.1980, the CRC, the sizes, the name's length.
        let common = [&20u16.to_le_bytes()[..], &[0; 6], &0x21u16.to_le_bytes(), &crc32(&bytes).to_le_bytes(), &size.to_le_bytes(), &size.to_le_bytes(), &(name.len() as u16).to_le_bytes(), &[0; 2]].concat();
        let local = [&0x0403_4b50u32.to_le_bytes()[..], &common, name.as_bytes()].concat();
        let at = u32::try_from(offset).map_err(too_big)?;
        central.extend([&0x0201_4b50u32.to_le_bytes()[..], &20u16.to_le_bytes(), &common, &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
        out.write_all(&local).and_then(|_| out.write_all(&bytes)).map_err(|e| e.to_string())?;
        offset += (local.len() + bytes.len()) as u64;
    }
    let count = (files.len() as u16).to_le_bytes();
    let end = [&0x0605_4b50u32.to_le_bytes()[..], &[0; 4], &count, &count, &(central.len() as u32).to_le_bytes(), &u32::try_from(offset).map_err(too_big)?.to_le_bytes(), &[0; 2]].concat();
    out.write_all(&central).and_then(|_| out.write_all(&end)).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
    drop(out);
    std::fs::rename(&part, target).map_err(|e| e.to_string())
}

/// PNG's CRC-32.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &b| (0..8).fold(crc ^ b as u32, |c, _| if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }))
}

pub fn tags_file(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.txt", path.to_string_lossy()))
}

#[derive(Default)]
struct Auto {
    running: bool,
    again: bool,
}

/// Beta (87): the template a download's name is made from when none is written.
pub const DEFAULT_TEMPLATE: &str = "{artist}/{id}.{ext}";

/// Where a download of `slide` goes in the download folder: downloads/<the file's own name>, or with the beta
/// template (`betaNameTemplate`, `downloadTemplate`) its words filled in. `pool`: the name of the pool being read.
pub fn download_name(store: &Store, slide: &Slide, pool: Option<&str>) -> String {
    if !store.flag("betaNameTemplate") {
        return format!("downloads/{}", safe_file_name(&slide.file_url));
    }
    let template = store.string("downloadTemplate").filter(|t| !t.trim().is_empty()).unwrap_or_else(|| DEFAULT_TEMPLATE.into());
    format!("downloads/{}", from_template(&template, slide, pool))
}

/// The template's words ({site} {id} {md5} {artist} {name} {ext} {date} {pool}) filled in, each folder and the name
/// made safe (no folder can lead out), and the file's ending added if the template has none.
fn from_template(template: &str, slide: &Slide, pool: Option<&str>) -> String {
    let own = safe_file_name(&slide.file_url);
    let (stem, ext) = own.rsplit_once('.').unwrap_or((&own, ""));
    let site = super::sites::Site::from_id(&slide.site_id).map_or(slide.site_id.clone(), |s| s.name().to_string());
    let artist = super::settings_ui::artist_of(slide).unwrap_or_else(|| "unknown_artist".into());
    let date = chrono::DateTime::from_timestamp(slide.timestamp(), 0).filter(|_| slide.timestamp() > 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    let id = super::slide::id_text(&slide.id);
    let words = [("{site}", site.as_str()), ("{id}", &id), ("{md5}", &slide.md5), ("{artist}", &artist), ("{name}", stem), ("{ext}", ext), ("{date}", &date), ("{pool}", pool.unwrap_or(""))];
    let mut parts: Vec<String> = template
        .split(['/', '\\'])
        .map(|part| clean_file_name(&words.iter().fold(part.to_string(), |p, (word, value)| p.replace(word, value))))
        .filter(|p| !p.is_empty())
        .collect();
    match parts.last_mut() {
        None => own,
        Some(last) => {
            if !template.contains("{ext}") && !ext.is_empty() {
                *last = format!("{last}.{ext}");
            }
            parts.join("/")
        }
    }
}

pub struct Downloader {
    pub engine: Engine,
    tx: Sender<Msg>,
    bulk_cancelled: Arc<AtomicBool>,
    auto: Arc<Mutex<Auto>>,
    timer: Arc<AtomicU64>,
}

impl Downloader {
    pub fn new(engine: Engine, tx: Sender<Msg>) -> Downloader {
        Downloader { engine, tx, bulk_cancelled: Arc::new(AtomicBool::new(false)), auto: Arc::default(), timer: Arc::default() }
    }

    fn say(engine: &Engine, tx: &Sender<Msg>, text: String) {
        let _ = tx.send(Msg::Notice(text));
        engine.wake();
    }

    /// <download folder>/`relative` (download_name), overwriting, and its tags beside it.
    pub fn download_one(&self, url: &str, tags: &str, relative: &str) {
        let name = relative.strip_prefix("downloads/").unwrap_or(relative).to_string();
        let target = match download_path(&self.engine.store, relative) {
            Ok(t) => t,
            Err(e) => return Self::say(&self.engine, &self.tx, e),
        };
        if let Some(dir) = target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::remove_file(tags_file(&target));
        let (engine, tx, url, tags) = (self.engine.clone(), self.tx.clone(), url.to_string(), tags.to_string());
        self.engine.rt.spawn(async move {
            let text = match download_file(&engine, &url, &target).await {
                Ok(_) => {
                    keep_tags(&engine.store, &target, &tags);
                    format!("Saved {name}")
                }
                Err(_) => format!("Download failed: {name}"),
            };
            Self::say(&engine, &tx, text);
        });
    }

    pub fn cancel_bulk(&self) {
        self.bulk_cancelled.store(true, Ordering::SeqCst);
    }

    /// Beta (90): a whole e621 pool as one CBZ (its pictures in order in a ZIP, which comic readers open) in the
    /// download folder. The pages come through download_file (the speed limit; a stopped one goes on where it was).
    pub fn pool_cbz(&self, id: u64) {
        let (engine, tx) = (self.engine.clone(), self.tx.clone());
        self.engine.rt.spawn(async move {
            let (Ok(text) | Err(text)) = cbz(&engine, &tx, id).await;
            Self::say(&engine, &tx, text);
        });
    }

    /// Download all favorites: (address, tags), 3 files at a time, into `folder` (like "MSG/favorites").
    pub fn download_many(&self, urls: Vec<(String, String)>, folder: &str) {
        self.bulk_cancelled.store(false, Ordering::SeqCst);
        let dir = match download_path(&self.engine.store, folder) {
            Ok(d) => d,
            Err(e) => return Self::say(&self.engine, &self.tx, e),
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return Self::say(&self.engine, &self.tx, e.to_string());
        }
        let total = urls.len();
        let (urls, next, counts) = (Arc::new(urls), Arc::new(AtomicUsize::new(0)), Arc::new([AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)]));
        let (engine, tx, cancelled) = (self.engine.clone(), self.tx.clone(), self.bulk_cancelled.clone());
        self.engine.rt.spawn(async move {
            let workers: Vec<_> = (0..3)
                .map(|_| {
                    let (engine, tx, urls, next, counts, dir, cancelled) = (engine.clone(), tx.clone(), urls.clone(), next.clone(), counts.clone(), dir.clone(), cancelled.clone());
                    tokio::spawn(async move {
                        loop {
                            let i = next.fetch_add(1, Ordering::SeqCst);
                            if i >= urls.len() || cancelled.load(Ordering::SeqCst) {
                                break;
                            }
                            let (url, tags) = &urls[i];
                            let path = dir.join(safe_file_name(url));
                            let slot = match download_file(&engine, url, &path).await {
                                Ok(Outcome::Downloaded) => 0,
                                Ok(Outcome::Skipped) => 1,
                                Err(_) => 2,
                            };
                            if slot < 2 {
                                keep_tags(&engine.store, &path, tags);
                            }
                            counts[slot].fetch_add(1, Ordering::SeqCst);
                            let done: usize = counts.iter().map(|c| c.load(Ordering::SeqCst)).sum();
                            if done.is_multiple_of(10) {
                                Self::say(&engine, &tx, format!("Downloading favorites: {done} / {}", urls.len()));
                            }
                        }
                    })
                })
                .collect();
            for worker in workers {
                let _ = worker.await;
            }
            let c = |i: usize| counts[i].load(Ordering::SeqCst);
            let stopped = if cancelled.load(Ordering::SeqCst) { " (stopped)" } else { "" };
            Self::say(&engine, &tx, format!("Downloaded {} of {total}, {} already there, {} failed{stopped}. Folder: {}", c(0), c(1), c(2), dir.display()));
        });
    }

    /// The background job: offline copies of the favorites and saved pools. `delay` lets a burst of changes settle.
    pub fn schedule(&self, delay: Duration) {
        let timer = self.timer.fetch_add(1, Ordering::SeqCst) + 1;
        let (engine, tx, auto, latest) = (self.engine.clone(), self.tx.clone(), self.auto.clone(), self.timer.clone());
        let this = Downloader { engine: self.engine.clone(), tx: self.tx.clone(), bulk_cancelled: self.bulk_cancelled.clone(), auto: self.auto.clone(), timer: self.timer.clone() };
        self.engine.rt.spawn(async move {
            sleep(delay).await;
            if latest.load(Ordering::SeqCst) != timer {
                return;
            }
            let store = engine.store.clone();
            if store.flag("offlineMode") || !(store.flag("autoDownloadFavorites") || store.flag("autoDownloadPools")) {
                return;
            }
            {
                let mut a = auto.lock().unwrap();
                if a.running {
                    a.again = true;
                    return;
                }
                a.running = true;
            }
            let mut new_files = 0;
            let status = match sync(&engine, &tx, &mut new_files).await {
                Ok(()) if new_files > 0 => format!("Offline copies: downloaded {new_files} new files."),
                Ok(()) => "Offline copies: everything is downloaded.".into(),
                Err(e) => {
                    this.schedule(Duration::from_secs(600));
                    format!("Offline copies stopped: {e}. Tries again later.")
                }
            };
            let again = {
                let mut a = auto.lock().unwrap();
                a.running = false;
                std::mem::take(&mut a.again)
            };
            let _ = tx.send(Msg::Downloaded(status));
            engine.wake();
            if again {
                this.schedule(Duration::from_secs(1));
            }
        });
    }
}

// e621's API from here, logged in (net::get), in e621's turn (net::turn).
pub async fn e621_json(engine: &Engine, path_and_query: &str) -> Result<Value, String> {
    let url = format!("https://e621.net{path_and_query}");
    net::turn(&url).await;
    let response = net::get(&engine.client, &engine.store, &url, Duration::from_secs(30)).await.map_err(|e| format!("e621: {e}"))?;
    let answer: Value = serde_json::from_slice(&response.bytes().await.map_err(|_| "e621 didn't answer".to_string())?).map_err(|_| "e621 sent something that isn't JSON".to_string())?;
    Ok(if path_and_query.starts_with("/posts.json") { super::sites::e621_old_posts(answer) } else { answer })
}

/// A change on the e621 account (a POST or DELETE with a form): with the login, in e621's turn, to e621 itself (not
/// e926 or a mirror). The answer as JSON (null when there is none). An error says what went wrong, without the address.
pub async fn e621_send(engine: &Engine, method: reqwest::Method, path: &str, form: &[(&str, String)]) -> Result<Value, String> {
    let store = &engine.store;
    if store.flag("offlineMode") {
        return Err("offline mode is on".into());
    }
    let (Some(login), Some(key)) = (store.string("e621Login"), store.string("e621ApiKey")) else {
        return Err("your e621 username and API key are needed (Settings › Sites & accounts)".into());
    };
    let url = format!("https://e621.net{path}");
    net::turn(&url).await;
    let response = engine.client.request(method, &url).form(form).basic_auth(login, Some(key)).timeout(Duration::from_secs(30)).send().await.map_err(|_| "e621 couldn't be reached".to_string())?;
    let status = response.status().as_u16();
    if net::is_challenge(response.headers()) {
        return Err(net::CHALLENGE.into());
    }
    let body = response.bytes().await.unwrap_or_default();
    let answer: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match status {
        200..=299 => Ok(answer),
        401 | 403 => Err(format!("e621 didn't accept the username and API key ({status})")),
        // e621 tells why in {"message": …} or {"reason": …}.
        _ => Err(answer["message"].as_str().or(answer["reason"].as_str()).map_or_else(|| format!("e621 error {status}"), String::from)),
    }
}

struct Job {
    url: String,
    path: PathBuf,
    tags: String,
}

fn wanted(store: &Store) -> bool {
    (store.flag("autoDownloadFavorites") || store.flag("autoDownloadPools")) && !store.flag("offlineMode")
}

async fn download_all(engine: &Engine, tx: &Sender<Msg>, jobs: Vec<Job>, label: String) -> (usize, usize, bool) {
    let jobs = Arc::new(jobs);
    let (next, done, failed) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let workers: Vec<_> = (0..3)
        .map(|_| {
            let (engine, tx, jobs, next, done, failed, label) = (engine.clone(), tx.clone(), jobs.clone(), next.clone(), done.clone(), failed.clone(), label.clone());
            tokio::spawn(async move {
                while next.load(Ordering::SeqCst) < jobs.len() && wanted(&engine.store) {
                    let n = next.fetch_add(1, Ordering::SeqCst);
                    let Some(job) = jobs.get(n) else { break };
                    match download_file(&engine, &job.url, &job.path).await {
                        Ok(Outcome::Downloaded) => {
                            keep_tags(&engine.store, &job.path, &job.tags);
                            done.fetch_add(1, Ordering::SeqCst);
                        }
                        Ok(Outcome::Skipped) => {}
                        Err(_) => {
                            failed.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    if (n + 1) % 20 == 0 {
                        Downloader::say(&engine, &tx, format!("{label}: {} / {}", n + 1, jobs.len()));
                    }
                }
            })
        })
        .collect();
    for worker in workers {
        let _ = worker.await;
    }
    // "stopped": the setting was turned off before every file was tried.
    (done.load(Ordering::SeqCst), failed.load(Ordering::SeqCst), next.load(Ordering::SeqCst) < jobs.len())
}

async fn sync(engine: &Engine, tx: &Sender<Msg>, new_files: &mut usize) -> Result<(), String> {
    let store = &engine.store;
    if store.flag("autoDownloadFavorites") {
        let dir = download_path(store, "MSG/favorites")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let jobs: Vec<Job> = store
            .get("personalListItems")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|item| Some((item["fileUrl"].as_str().filter(|u| net::web_url(u).is_some())?.to_string(), item["tags"].as_str().unwrap_or("").to_string())))
            .map(|(url, tags)| Job { path: dir.join(safe_file_name(&url)), url, tags })
            .filter(|job| !job.path.exists())
            .collect();
        if !jobs.is_empty() {
            *new_files += download_all(engine, tx, jobs, "Favorites".into()).await.0;
        }
    }
    if store.flag("autoDownloadPools") {
        for pool in store.get("savedPools").and_then(|p| p.as_array().cloned()).unwrap_or_default() {
            if !store.flag("autoDownloadPools") {
                break;
            }
            let id = pool["id"].as_u64().unwrap_or(0);
            let finished = store.get("downloadedPools").and_then(|f| f[id.to_string()].as_f64());
            if finished.is_some_and(|done| done >= pool["count"].as_f64().unwrap_or(f64::MAX)) {
                continue;
            }
            let info = e621_json(engine, &format!("/pools/{id}.json")).await?;
            let ids: Vec<u64> = info["post_ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
            let mut urls = HashMap::new();
            for chunk in ids.chunks(100) {
                let list: Vec<String> = chunk.iter().map(u64::to_string).collect();
                let data = e621_json(engine, &format!("/posts.json?limit=100&tags=id:{}", list.join(","))).await?;
                for post in data["posts"].as_array().into_iter().flatten() {
                    if let (Some(post_id), Some(url)) = (post["id"].as_u64(), post["file"]["url"].as_str()) {
                        urls.insert(post_id, (url.to_string(), super::sites::e621_tags(post)));
                    }
                }
            }
            let name = info["name"].as_str().unwrap_or("pool").replace('_', " ");
            let folder = clean_file_name(&format!("{name} ({})", info["id"].as_u64().unwrap_or(id)));
            let dir = download_path(store, &format!("MSG/pools/{folder}"))?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let width = ids.len().to_string().len().max(3);
            let jobs: Vec<Job> = ids
                .iter()
                .enumerate()
                .filter_map(|(i, post_id)| urls.get(post_id).map(|found| (i + 1, found)))
                .map(|(page, (url, tags))| Job { url: url.clone(), path: dir.join(format!("{page:0>width$} {}", safe_file_name(url))), tags: tags.clone() })
                .filter(|job| !job.path.exists())
                .collect();
            let (done, failed, stopped) = if jobs.is_empty() { (0, 0, false) } else { download_all(engine, tx, jobs, name).await };
            *new_files += done;
            // Done when every page that has a file is here; a pool that grows later is checked again.
            if failed == 0 && !stopped {
                let mut data = store.data.lock().unwrap();
                let mut finished = data.get("downloadedPools").and_then(|f| f.as_object().cloned()).unwrap_or_default();
                finished.insert(id.to_string(), json!(ids.len()));
                data.insert("downloadedPools".into(), Value::Object(finished));
                drop(data);
                store.save();
            }
        }
    }
    Ok(())
}

/// The downloaded copies by site file name (the page number in front of a pool file is dropped), so a
/// picture that is on the disk is shown from there.
pub fn local_copies(store: &Store) -> HashMap<String, String> {
    let folders: Vec<String> = ["MSG/favorites", "MSG/pools"].iter().filter_map(|f| download_path(store, f).ok()).filter(|d| d.exists()).map(|d| d.to_string_lossy().into_owned()).collect();
    list_local_media(&folders)
        .into_iter()
        .map(|f| {
            let name = Path::new(&f.abs).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let plain = match name.split_once(' ') {
                Some((number, rest)) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
                _ => name,
            };
            (plain, f.abs)
        })
        .collect()
}

/// The file that stands in for `url` when it is downloaded, else the address itself.
pub fn display_url(copies: &HashMap<String, String>, url: &str) -> String {
    if copies.is_empty() || net::web_url(url).is_none() {
        return url.to_string();
    }
    let name = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let name = urlencoding::decode(name).map(|n| n.into_owned()).unwrap_or_else(|_| name.to_string());
    copies.get(&name).cloned().unwrap_or_else(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_a_template() {
        let groups = serde_json::json!({"artist": ["some_artist"]}).as_object().cloned();
        let slide = Slide { site_id: "E621".into(), id: Value::from(42), md5: "abc".into(), file_url: "https://x/aa/bb/abc.png?1".into(), date: "2025-11-29T12:00:00.000Z".into(), tag_groups: groups, ..Default::default() };
        assert_eq!(from_template(DEFAULT_TEMPLATE, &slide, None), "some_artist/42.png");
        assert_eq!(from_template("{site}/{pool}/{date} {md5}", &slide, Some("My: pool")), "e621/My_ pool/2025-11-29 abc.png");
        // No way out of the folder, and nothing left of a template is the file's own name.
        assert_eq!(from_template("../../{name}", &slide, None), "abc.png");
        assert_eq!(from_template("{pool}", &slide, None), "abc.png");
        let unknown = Slide { tag_groups: None, ..slide };
        assert_eq!(from_template(DEFAULT_TEMPLATE, &unknown, None), "unknown_artist/42.png");
    }

    #[test]
    fn tags_go_beside_the_file_and_come_back() {
        let dir = std::env::temp_dir().join("msg-tags-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        write_tags(&file, " red_fox  snow ");
        assert_eq!(std::fs::read_to_string(tags_file(&file)).unwrap(), "red_fox\r\nsnow\r\n");
        write_tags(&file, "other"); // one already there stays
        assert_eq!(super::super::files::sidecar_tags(&file.to_string_lossy()).as_deref(), Some("red_fox snow"));
        std::fs::write(dir.join("b.png.txt"), "Blue Sky\n\n  wolf \n").unwrap();
        assert_eq!(super::super::files::sidecar_tags(&dir.join("b.png").to_string_lossy()).as_deref(), Some("blue_sky wolf"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tags_go_inside_jpeg_and_png() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        let packet = xmp_packet(&["red_fox", "a<b"]);
        assert!(packet.contains("<rdf:li>red_fox</rdf:li><rdf:li>a&lt;b</rdf:li>"));
        let picture = image::DynamicImage::new_rgb8(4, 4);
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            picture.write_to(&mut bytes, format).unwrap();
            let with = with_xmp(bytes.get_ref(), &packet).unwrap();
            // Still a picture, the packet is in it, and a second time adds nothing.
            assert_eq!(image::load_from_memory_with_format(&with, format).unwrap().width(), 4);
            assert!(with.windows(packet.len()).any(|w| w == packet.as_bytes()));
            assert!(with_xmp(&with, &packet).is_none());
        }
        assert!(with_xmp(b"GIF89a", &packet).is_none());
    }

    #[test]
    fn pages_go_into_a_zip() {
        let dir = std::env::temp_dir().join("msg-cbz-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pages: Vec<PathBuf> = [("0001.jpg", &b"one"[..]), ("0002.png", b"page two")]
            .iter()
            .map(|(name, bytes)| {
                std::fs::write(dir.join(name), bytes).unwrap();
                dir.join(name)
            })
            .collect();
        write_zip(&dir.join("a.cbz"), &pages).unwrap();
        let zip = std::fs::read(dir.join("a.cbz")).unwrap();
        let end = &zip[zip.len() - 22..];
        assert_eq!((&end[..4], u16::from_le_bytes([end[10], end[11]])), (&0x0605_4b50u32.to_le_bytes()[..], 2));
        // The second page's central entry (after the first one's 46 bytes and name) says where its header is.
        let second = u32::from_le_bytes(end[16..20].try_into().unwrap()) as usize + 46 + 8;
        let at = u32::from_le_bytes(zip[second + 42..second + 46].try_into().unwrap()) as usize;
        assert_eq!((&zip[at + 30..at + 38], &zip[at + 38..at + 46]), (&b"0002.png"[..], &b"page two"[..]));
        assert_eq!(u32::from_le_bytes(zip[at + 14..at + 18].try_into().unwrap()), crc32(b"page two"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_downloads_share_the_limit() {
        let (mut free, now) = (None, Instant::now());
        assert_eq!(book(&mut free, now, 500, 1000.0), Duration::from_millis(500));
        // Another download at the same time waits behind it.
        assert_eq!(book(&mut free, now, 500, 1000.0), Duration::from_millis(1000));
        assert_eq!(book(&mut free, now + Duration::from_secs(10), 500, 1000.0), Duration::from_millis(500));
    }

    #[test]
    fn downloaded_copy_replaces_url() {
        let copies: HashMap<String, String> = [("a b.jpg".to_string(), "C:/x/a b.jpg".to_string())].into();
        assert_eq!(display_url(&copies, "https://s/data/a%20b.jpg?x=1"), "C:/x/a b.jpg");
        assert_eq!(display_url(&copies, "https://s/other.jpg"), "https://s/other.jpg");
        assert_eq!(display_url(&HashMap::new(), "https://s/a.jpg"), "https://s/a.jpg");
    }
}
