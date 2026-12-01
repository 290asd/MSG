// Everything chrome.storage.sync/local held in the extension lives in one JSON file (settings.json).
// The file holds the favorites too (several MB), so writes are grouped: one when the changes stop for 300 ms, off the
// main thread, to a temporary file first so a crash mid-write can't corrupt it.
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Store {
    pub data: Mutex<Map<String, Value>>,
    file: PathBuf,
    pending: AtomicBool,
    // The last change, so a write waits till the changes stop (a slider being dragged is written once).
    changed: Mutex<Instant>,
    // One write at a time, the newest last.
    writing: Mutex<()>,
    /// No settings.json of MSG's own was found at start (the onboarding page is shown).
    pub first_run: bool,
    /// On the first run, the old BooruSlideshow settings were found and copied over.
    pub imported: bool,
    /// settings.json couldn't be read, so it was moved here and MSG started empty.
    pub broken: Option<PathBuf>,
    /// Held while the program runs; Windows releases it when the process ends, even after a crash. None when only
    /// looking (the screensaver, beta 122), which never writes.
    _lock: Option<std::fs::File>,
}

impl Store {
    /// `dir` is the user data folder (<config>/MSG).
    /// `legacy_dir` is the folder used before the rename to MSG; its settings.json is copied over on the first start.
    /// Fails when another MSG already uses the folder (each writes its whole copy, so the
    /// other's changes would be lost), or when settings.json can't be read and can't be put aside.
    pub fn load(dir: PathBuf, legacy_dir: PathBuf) -> Result<Arc<Store>, String> {
        let _ = std::fs::create_dir_all(&dir);
        let lock = std::fs::File::create(dir.join("settings.lock")).map_err(|e| format!("{} can't be opened ({e}).", dir.display()))?;
        if lock.try_lock().is_err() {
            return Err("MSG is already running. Only one can use the settings at a time.".into());
        }
        let file = dir.join("settings.json");
        let mut broken = None;
        let (data, fresh, imported) = match std::fs::read(&file) {
            Ok(bytes) => match parse(&bytes) {
                Some(data) => (data, false, false),
                // A file that can't be read is never written over: it is put aside and MSG starts empty.
                None => {
                    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                    let aside = dir.join(format!("settings.broken-{secs}.json"));
                    if let Err(e) = std::fs::rename(&file, &aside) {
                        return Err(format!("{} can't be read and couldn't be put aside ({e}). Fix or move it by hand.", file.display()));
                    }
                    broken = Some(aside);
                    (Map::new(), true, false)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::read(legacy_dir.join("settings.json")).ok().and_then(|b| parse(&b)) {
                    Some(data) => (data, true, true),
                    None => (Map::new(), true, false),
                }
            }
            Err(e) => return Err(format!("{} can't be read ({e}).", file.display())),
        };
        let store = Arc::new(Store {
            data: Mutex::new(data),
            file,
            pending: AtomicBool::new(false),
            changed: Mutex::new(Instant::now()),
            writing: Mutex::new(()),
            first_run: fresh,
            imported,
            broken,
            _lock: Some(lock),
        });
        if fresh {
            store.save();
        }
        Ok(store)
    }

    /// Beta (122): the settings to look at only, while MSG itself may be open (the screensaver): no lock, and
    /// nothing is ever written.
    pub fn load_to_look(dir: PathBuf) -> Arc<Store> {
        let file = dir.join("settings.json");
        let data = std::fs::read(&file).ok().and_then(|b| parse(&b)).unwrap_or_default();
        Arc::new(Store {
            data: Mutex::new(data),
            file,
            pending: AtomicBool::new(false),
            changed: Mutex::new(Instant::now()),
            writing: Mutex::new(()),
            first_run: false,
            imported: false,
            broken: None,
            _lock: None,
        })
    }

    /// Writes the file once nothing has changed for 300 ms.
    pub fn save(self: &Arc<Self>) {
        const QUIET: Duration = Duration::from_millis(300);
        *self.changed.lock().unwrap() = Instant::now();
        if self.pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = Arc::clone(self);
        std::thread::spawn(move || {
            loop {
                let quiet = store.changed.lock().unwrap().elapsed();
                if quiet >= QUIET {
                    break;
                }
                std::thread::sleep(QUIET - quiet);
            }
            store.flush();
        });
    }

    /// Writes right away if a write is waiting; also called on quit.
    pub fn flush(&self) {
        let _writing = self.writing.lock().unwrap();
        // Only looking (load_to_look): the file stays as it is.
        if !self.pending.swap(false, Ordering::SeqCst) || self._lock.is_none() {
            return;
        }
        // A copy is quicker than the JSON, so the window waits for the lock only that long.
        let data = self.data.lock().unwrap().clone();
        let json = serde_json::to_vec(&data).unwrap_or_default();
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.file.with_extension("json.tmp");
        // sync_all before the rename, or a power cut can leave an empty settings.json behind.
        let written = std::fs::File::create(&tmp).and_then(|mut f| {
            std::io::Write::write_all(&mut f, &json)?;
            f.sync_all()
        });
        if let Err(e) = written.and_then(|_| std::fs::rename(&tmp, &self.file)) {
            eprintln!("Saving the settings failed: {e}");
        }
    }

    /// A sealed key (`encryptKeys`) comes out open.
    pub fn get(&self, key: &str) -> Option<Value> {
        match self.data.lock().unwrap().get(key) {
            Some(Value::String(s)) if s.starts_with(crate::secret::PREFIX) => Some(Value::String(crate::secret::open(s))),
            other => other.cloned(),
        }
    }

    /// Reads a value without copying it (for big ones read often).
    pub fn with<R>(&self, key: &str, read: impl FnOnce(Option<&Value>) -> R) -> R {
        read(self.data.lock().unwrap().get(key))
    }

    /// A setting that is on or off; one never set is its default (`DEFAULT_ON`).
    pub fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(DEFAULT_ON.contains(&key))
    }

    /// A number setting; one never set (or not a number) is its default (`number_default`).
    pub fn number(&self, key: &str) -> f64 {
        let value = match self.get(key) {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => s.trim().parse().ok(),
            _ => None,
        };
        value.unwrap_or_else(|| number_default(key))
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.get(key) {
            Some(Value::String(s)) if !s.is_empty() => Some(s),
            _ => None,
        }
    }

    /// Where the daily backups go: the folder the user chose (`backupFolder`), or `backups` beside settings.json.
    pub fn backup_folder(&self) -> PathBuf {
        self.string("backupFolder").map_or_else(|| self.file.with_file_name("backups"), PathBuf::from)
    }

    /// Today's backup, unless there is one already (encrypted or not).
    pub fn backup_daily(&self) -> Result<(), String> {
        let (folder, name) = (self.backup_folder(), backup_name());
        if !["", ENCRYPTED].iter().any(|end| folder.join(format!("{name}{end}")).exists()) {
            self.backup()?;
        }
        Ok(())
    }

    /// The backups' key when they are to be encrypted (`backupEncrypt`, `backupKey`); an error when they are but the
    /// key is gone (a sealed key on another computer), so nothing unencrypted is written by mistake.
    pub fn backup_key(&self) -> Result<Option<[u8; 16]>, String> {
        if !self.flag("backupEncrypt") {
            return Ok(None);
        }
        self.string("backupKey").and_then(|k| crate::secret::parse_key(&k)).map(Some).ok_or_else(|| "the backups are to be encrypted, but their key is missing".into())
    }

    /// Copies the settings with the favorites into the backup folder as settings-<date>.json, without the keys
    /// (the folder may be a cloud's), and keeps the newest `BACKUPS`. Encrypted (`backup_key`), each file gets
    /// ".enc" and the unencrypted lists beside them go. Fails with the folder and the reason.
    pub fn backup(&self) -> Result<PathBuf, String> {
        self.write_backup(&backup_name(), true)
    }

    /// The settings as they were before a restore, under a name of their own: the copy being restored (often
    /// today's) isn't written over, and the daily pruning leaves it be.
    pub fn backup_before_restore(&self) -> Result<PathBuf, String> {
        self.write_backup(&format!("settings-before-restore-{}.json", chrono::Local::now().format("%Y-%m-%d-%H%M%S")), false)
    }

    /// `daily`: also the lists, and the oldest daily copies go.
    fn write_backup(&self, name: &str, daily: bool) -> Result<PathBuf, String> {
        let cipher = self.backup_key()?;
        let folder = self.backup_folder();
        let fail = |e: std::io::Error| format!("{} ({e})", folder.display());
        std::fs::create_dir_all(&folder).map_err(fail)?;
        let mut data = self.data.lock().unwrap().clone();
        for key in SECRETS {
            data.remove(key);
        }
        let write = |path: PathBuf, bytes: &[u8]| {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path))
        };
        let (end, other) = if cipher.is_some() { (ENCRYPTED, "") } else { ("", ENCRYPTED) };
        let pack = |bytes: Vec<u8>| match cipher {
            Some(key) => crate::secret::encrypt(&key, &bytes),
            None => bytes,
        };
        let file = folder.join(format!("{name}{end}"));
        write(file.clone(), &pack(serde_json::to_vec(&data).unwrap_or_default())).map_err(fail)?;
        if !daily {
            return Ok(file);
        }
        for (name, table) in lists_as_csv(&data) {
            write(folder.join(format!("{name}{end}")), &pack(table.into_bytes())).map_err(fail)?;
            let _ = std::fs::remove_file(folder.join(format!("{name}{other}")));
        }
        // Only MSG's own backups go (the folder may hold other things): settings-YYYY-MM-DD.json(.enc).
        let ours_name = |n: &str| n.starts_with("settings-") && (n.len() == 24 && n.ends_with(".json") || n.len() == 28 && n.ends_with(".json.enc"));
        let mut ours: Vec<PathBuf> = std::fs::read_dir(&folder).map_err(fail)?.filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(ours_name))
            .collect();
        ours.sort();
        for old in ours.iter().rev().skip(BACKUPS) {
            let _ = std::fs::remove_file(old);
        }
        Ok(file)
    }
}

/// The API and access keys and the backups' own key: left out of the backups.
pub const SECRETS: [&str; 8] = ["e621ApiKey", "derpibooruApiKey", "tantabusApiKey", "gelbApiKey", "rule34ApiKey", "hydrusKey", "backupKey", "pinLock"];

/// The end of an encrypted backup file's name.
pub const ENCRYPTED: &str = ".enc";

/// How many daily backups are kept.
const BACKUPS: usize = 7;

fn backup_name() -> String {
    format!("settings-{}.json", chrono::Local::now().format("%Y-%m-%d"))
}

/// The favorites and the follows as tables, for a spreadsheet or another program (the newest only).
fn lists_as_csv(data: &Map<String, Value>) -> [(&'static str, String); 2] {
    let text = |v: &Value, key: &str| match &v[key] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let list = |key: &str| data.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let favorites = list("personalListItems").into_iter().map(|f| ["siteId", "viewableWebsitePostUrl", "fileUrl", "md5", "date", "tags"].map(|k| text(&f, k)));
    let following = list("readingList").into_iter().map(|r| {
        let sites = r["sites"].as_array().map(|s| s.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default();
        [text(&r, "tags"), sites, if r["auto"] == true { "yes".into() } else { String::new() }]
    });
    [
        ("favorites.csv", csv(["site", "post", "file", "md5", "date", "tags"], favorites)),
        ("following.csv", csv(["tags", "sites", "auto"], following)),
    ]
}

/// With a byte order mark, so Excel reads it as UTF-8.
fn csv<const N: usize>(header: [&str; N], rows: impl Iterator<Item = [String; N]>) -> String {
    let field = |f: &String| if f.contains(['"', ',', '\n', '\r']) { format!("\"{}\"", f.replace('"', "\"\"")) } else { f.clone() };
    let mut out = format!("\u{FEFF}{}\r\n", header.join(","));
    for row in rows {
        out += &row.iter().map(field).collect::<Vec<_>>().join(",");
        out += "\r\n";
    }
    out
}

// Every setting's default, in one place for the window, the Settings page and the background jobs.
// A flag not listed here is off.
const DEFAULT_ON: &[&str] = &[
    "audioGuard", "autoFitSlide", "autoUpdate", "e621TagCategories", "gestures", "hydrusFavorites", "includeGifs", "includeImages", "includeSafe",
    "includeWebms", "mosaicFirst", "quickCards", "showDownloadButton", "showThumbs", "slideTick", "spinLogo",
    "storeHistory", "syncE621Favorites", "useLocalCopies", "videoAutoplay",
];

/// A number not listed here is 0.
fn number_default(key: &str) -> f64 {
    match key {
        "autoFollowArtists" => 10.0,
        "diskCacheDays" => 30.0,
        "diskCacheMB" => 1024.0,
        "downloadLimitKB" => 2048.0,
        "notifyMinutes" => 30.0,
        "puryfiPort" => 8645.0,
        "readingThumbWidth" => 220.0,
        "secondsPerSlide" => 6.0,
        "thumbHeight" => 42.0,
        "uiScale" => 1.0,
        "videoVolume" => 0.5,
        _ => 0.0,
    }
}

fn parse(bytes: &[u8]) -> Option<Map<String, Value>> {
    match serde_json::from_slice(bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    // The pages iterate some saved objects in order, so a save must not sort the keys.
    #[test]
    fn keeps_key_order() {
        let text = r#"{"b":1,"a":{"z":1,"y":2}}"#;
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&value).unwrap(), text);
    }

    // A setting never set reads as its default; a set one as itself, also a number saved as text.
    #[test]
    fn defaults() {
        let dir = std::env::temp_dir().join("msg-native-defaults");
        let _ = std::fs::remove_dir_all(&dir);
        let store = super::Store::load(dir.clone(), dir.join("none")).unwrap();
        assert!(store.flag("spinLogo") && !store.flag("offlineMode"));
        assert_eq!((store.number("secondsPerSlide"), store.number("hydrusHomeDays")), (6.0, 0.0));
        store.data.lock().unwrap().insert("spinLogo".into(), false.into());
        store.data.lock().unwrap().insert("secondsPerSlide".into(), " 2.5".into());
        assert!(!store.flag("spinLogo"));
        assert_eq!(store.number("secondsPerSlide"), 2.5);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A settings.json that doesn't parse is put aside, never written over.
    #[test]
    fn keeps_a_broken_file() {
        let dir = std::env::temp_dir().join("msg-native-broken");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), b"{\"favorites\": [1, 2").unwrap();
        let store = super::Store::load(dir.clone(), dir.join("none")).unwrap();
        assert!(super::Store::load(dir.clone(), dir.join("none")).is_err(), "a second instance is refused");
        let aside = store.broken.clone().expect("put aside");
        assert_eq!(std::fs::read(&aside).unwrap(), b"{\"favorites\": [1, 2");
        assert!(store.first_run);
        store.flush();
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), b"{}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A backup leaves the keys out, keeps the newest seven of its own and nothing else is touched.
    #[test]
    fn backups() {
        let dir = std::env::temp_dir().join("msg-native-backup");
        let _ = std::fs::remove_dir_all(&dir);
        let store = super::Store::load(dir.clone(), dir.join("none")).unwrap();
        let folder = dir.join("copies");
        std::fs::create_dir_all(&folder).unwrap();
        for day in 1..=8 {
            std::fs::write(folder.join(format!("settings-2020-01-0{day}.json")), b"{}").unwrap();
        }
        std::fs::write(folder.join("notes.json"), b"mine").unwrap();
        for (key, value) in [("backupFolder", folder.to_str().unwrap()), ("e621ApiKey", "secret"), ("e621Login", "me")] {
            store.data.lock().unwrap().insert(key.into(), value.into());
        }
        store.data.lock().unwrap().insert("personalListItems".into(), serde_json::json!([{"siteId": "E621", "id": 7, "md5": "ab", "tags": "say_\"hi\",x"}]));
        store.data.lock().unwrap().insert("readingList".into(), serde_json::json!([{"tags": "wolf", "sites": ["E621", "DANBOORU"], "auto": true}]));
        let file = store.backup().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"e621Login\":\"me\"") && !text.contains("secret"));
        let table = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(table("favorites.csv"), "\u{FEFF}site,post,file,md5,date,tags\r\nE621,,,ab,,\"say_\"\"hi\"\",x\"\r\n");
        assert_eq!(table("following.csv"), "\u{FEFF}tags,sites,auto\r\nwolf,E621 DANBOORU,yes\r\n");
        let mut left: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left.len(), 10, "seven backups, the two tables and notes.json: {left:?}");
        assert!(left.contains(&"notes.json".to_string()) && !left.contains(&"settings-2020-01-02.json".to_string()));
        // Encrypted: the same files with ".enc", the unencrypted lists go, and only the key opens them.
        store.data.lock().unwrap().insert("backupEncrypt".into(), true.into());
        assert!(store.backup().is_err(), "without its key nothing is written unencrypted by mistake");
        let key = crate::secret::new_key();
        store.data.lock().unwrap().insert("backupKey".into(), crate::secret::key_text(&key).into());
        let file = store.backup().unwrap();
        assert!(file.to_string_lossy().ends_with(".json.enc") && !folder.join("favorites.csv").exists());
        let json = String::from_utf8(crate::secret::decrypt(&key, &std::fs::read(&file).unwrap()).unwrap()).unwrap();
        assert!(json.contains("\"e621Login\":\"me\"") && !json.contains("backupKey"));
        let table = crate::secret::decrypt(&key, &std::fs::read(folder.join("favorites.csv.enc")).unwrap()).unwrap();
        assert!(String::from_utf8(table).unwrap().starts_with("\u{FEFF}site,post"));
        // The copy before a restore doesn't write over today's.
        let today = std::fs::read(&file).unwrap();
        let before = store.backup_before_restore().unwrap();
        assert!(before.file_name().unwrap().to_string_lossy().starts_with("settings-before-restore-") && std::fs::read(&file).unwrap() == today);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
