// New versions from the GitHub releases (Settings › About, `autoUpdate`, on unless turned off): at each start the
// newest release's exe is fetched, checked against the release's SHA-256 and put in place of the running one, which
// Windows lets be renamed while it runs. The new version starts the next time. A build in cargo's target folder is
// never replaced. The same way libmpv comes when it isn't on the computer (install_mpv).
use super::net;
use super::session::{Engine, Msg};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

const REPO: &str = "290asd/MSG";
const ASSET: &str = "MSG-windows-x64.exe";

/// The running exe, unless it is cargo's (target/<profile>/MSG.exe).
fn installed_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let in_target = exe.parent()?.parent()?.file_name().is_some_and(|n| n == "target");
    (!in_target).then_some(exe)
}

/// MSG.exe.new, MSG.exe.old.
fn beside(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Removes the version the last update replaced.
pub fn clean_up() {
    if let Some(exe) = installed_exe() {
        let _ = std::fs::remove_file(beside(&exe, ".old"));
    }
}

/// A part of a beta's name (2.8.0-beta.2: "beta", 2): numbers come before words, as in semver.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Word(String),
}

/// A version (v1.2.3 or 1.2.3-beta.4) in semver's order: a beta comes before its release.
fn version(v: &str) -> Option<([u64; 3], bool, Vec<Part>)> {
    let (core, beta) = match v.trim_start_matches('v').split_once('-') {
        Some((core, beta)) => (core, Some(beta)),
        None => (v.trim_start_matches('v'), None),
    };
    let core: Vec<u64> = core.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let parts = beta.map(|b| b.split('.').map(|p| p.parse().map_or_else(|_| Part::Word(p.into()), Part::Number)).collect()).unwrap_or_default();
    Some((core.try_into().ok()?, beta.is_none(), parts))
}

/// Whether the release `tag` (v1.2.3) is newer than `current` (1.2.3). A beta tag (v1.2.3-beta.1) only with
/// `betas`, and a tag of another form never.
fn newer(tag: &str, current: &str, betas: bool) -> bool {
    matches!((version(tag), version(current)), (Some(a), Some(b)) if (betas || a.1) && a > b)
}

/// The word a pre-release's name starts with (2.8.0-beta.2: beta, 2.8.0-algo.1: algo): its channel. None for a
/// release.
fn channel(v: &str) -> Option<&str> {
    v.trim_start_matches('v').split_once('-').map(|(_, pre)| pre.split('.').next().unwrap_or(""))
}

/// The newest of the releases (not drafts): releases, and the pre-releases of `channel` (betas, or the algorithms'
/// own builds), so a build stays on its own line until a release comes.
fn newest<'a>(releases: &'a [Value], channel_now: &str) -> Option<&'a Value> {
    releases
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| r["tag_name"].as_str().filter(|t| channel(t).is_none_or(|c| c == channel_now)).and_then(version).map(|v| (v, r)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

/// In the background; tells only when a new version was installed or the install failed.
pub fn install_latest(engine: &Engine, tx: Sender<Msg>) {
    let Some(exe) = installed_exe() else { return };
    // The test hook pretends to be an older version.
    let current = std::env::var("MSG_UPDATE_FROM").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string());
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        let message = match update(&engine, exe, &current).await {
            Ok(Some(version)) => format!("MSG {version} is installed. It starts the next time you open MSG."),
            Ok(None) => return,
            Err(e) => format!("Updating MSG failed: {e}"),
        };
        let _ = tx.send(Msg::Notice(message));
        engine.wake();
    });
}

/// The newest release's address, the last releases' (betas too) and where their files are; MSG_RELEASES points a
/// test at a server of its own.
fn releases() -> (String, String, String) {
    match std::env::var("MSG_RELEASES") {
        Ok(base) => (format!("{base}/latest"), format!("{base}/releases"), format!("{base}/")),
        Err(_) => (
            format!("https://api.github.com/repos/{REPO}/releases/latest"),
            // GitHub lists them by version, not by date (beta.N before algo.N), so many are read for one line's newest.
            format!("https://api.github.com/repos/{REPO}/releases?per_page=100"),
            format!("https://github.com/{REPO}/releases/download/"),
        ),
    }
}

/// The newest release, if GitHub answers (no answer is no error: the next start asks again); with `betas` the
/// newest of the last releases and of this build's channel's pre-releases (Settings › Beta, `betaUpdates`; a
/// release follows the betas).
async fn latest(engine: &Engine, betas: bool, current: &str) -> Option<Value> {
    let (one, all, _) = releases();
    let text = net::get_text(&engine.client, &engine.store, if betas { &all } else { &one }).await.ok()?;
    let answer: Value = serde_json::from_str(&text).ok()?;
    if betas { newest(answer.as_array()?, channel(current).unwrap_or("beta")).cloned() } else { Some(answer) }
}

/// A file of the release, checked against the .sha256 beside it. Nothing when the release doesn't have both
/// (a release gets its files a moment after it is made).
async fn fetch(engine: &Engine, release: &Value, name: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
    let download = releases().2;
    let url = |name: &str| {
        let found = release["assets"].as_array()?.iter().find(|a| a["name"] == name)?;
        found["browser_download_url"].as_str().filter(|url| url.starts_with(&download)).map(String::from)
    };
    let (Some(file), Some(sum)) = (url(name), url(&format!("{name}.sha256"))) else { return Ok(None) };
    let sum = net::get_text(&engine.client, &engine.store, &sum).await?;
    let bytes = net::read_at_most(net::get(&engine.client, &engine.store, &file, Duration::from_secs(900)).await?, max).await?;
    if !sum.to_lowercase().starts_with(&hex(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref())) {
        return Err(format!("{name} didn't match its checksum"));
    }
    Ok(Some(bytes))
}

/// The new version, once it is in place. Nothing when there is nothing newer, or no answer.
async fn update(engine: &Engine, exe: PathBuf, current: &str) -> Result<Option<String>, String> {
    let betas = engine.store.flag("betaUpdates");
    let Some(release) = latest(engine, betas, current).await else { return Ok(None) };
    let tag = release["tag_name"].as_str().unwrap_or("");
    if !newer(tag, current, betas) {
        return Ok(None);
    }
    let Some(bytes) = fetch(engine, &release, ASSET, 200 << 20).await? else { return Ok(None) };
    let place = exe.clone();
    tokio::task::spawn_blocking(move || put_in_place(&place, &bytes))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{} couldn't be replaced ({e})", exe.display()))?;
    Ok(Some(tag.trim_start_matches('v').to_string()))
}

/// Videos without handwork: libmpv comes from the newest release (the build copies it there from
/// zhongfly/mpv-winbuild) into video::fetched_library(), and the window then makes the player.
pub fn install_mpv(engine: &Engine, tx: Sender<Msg>) {
    let engine = engine.clone();
    engine.rt.clone().spawn(async move {
        let Some(release) = latest(&engine, false, "").await else { return };
        let message = match fetch(&engine, &release, "libmpv-2.dll", 400 << 20).await {
            Ok(Some(bytes)) => match tokio::task::spawn_blocking(move || write_file(&super::video::fetched_library(), &bytes)).await {
                Ok(Ok(())) => Msg::VideoReady,
                Ok(Err(e)) => Msg::Notice(format!("libmpv for the videos couldn't be saved ({e})")),
                Err(e) => Msg::Notice(format!("libmpv for the videos couldn't be saved ({e})")),
            },
            Ok(None) => return,
            Err(e) => Msg::Notice(format!("Fetching libmpv for the videos failed: {e}")),
        };
        let _ = tx.send(message);
        engine.wake();
    });
}

fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = beside(path, ".tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// The new exe beside the running one, the running one aside, the new one in its place (and back if that fails).
fn put_in_place(exe: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (new, old) = (beside(exe, ".new"), beside(exe, ".old"));
    std::fs::write(&new, bytes)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)?;
    std::fs::rename(&new, exe).inspect_err(|_| {
        let _ = std::fs::rename(&old, exe);
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::{newer, newest};

    #[test]
    fn only_a_newer_release_is_taken() {
        assert!(newer("v2.6.5", "2.6.4", false) && newer("v2.10.0", "2.9.9", false) && newer("v3.0.0", "2.6.4", false));
        for tag in ["v2.6.4", "v2.6.3", "v2.7.0-beta", "v2.6", ""] {
            assert!(!newer(tag, "2.6.4", false), "{tag}");
        }
        // A beta only when betas are wanted, in semver's order; a beta never goes back to an older release.
        assert!(newer("v2.8.0-beta.2", "2.8.0-beta.1", true) && newer("v2.8.0-beta.10", "2.8.0-beta.9", true));
        assert!(newer("v2.8.0", "2.8.0-beta.3", false) && newer("v2.8.0-beta.1", "2.7.0", true));
        assert!(!newer("v2.8.0-beta.2", "2.8.0-beta.1", false) && !newer("v2.7.0", "2.8.0-beta.1", false) && !newer("v2.8.0-beta.1", "2.8.0", true));
    }

    #[test]
    fn the_newest_of_the_releases() {
        let list: serde_json::Value = serde_json::json!([
            {"tag_name": "v2.7.0"}, {"tag_name": "v2.8.0-beta.2"}, {"tag_name": "v2.8.0-beta.10"}, {"tag_name": "v2.8.0-algo.1"},
            {"tag_name": "v2.9.0", "draft": true}, {"tag_name": "nightly"}
        ]);
        let list = list.as_array().unwrap();
        assert_eq!(newest(list, "beta").unwrap()["tag_name"], "v2.8.0-beta.10");
        // The algorithms' builds stay on their own line, and a release is taken on either.
        assert_eq!(newest(list, "algo").unwrap()["tag_name"], "v2.8.0-algo.1");
        let released = serde_json::json!([{"tag_name": "v2.8.0-algo.1"}, {"tag_name": "v2.8.0"}]);
        assert_eq!(newest(released.as_array().unwrap(), "algo").unwrap()["tag_name"], "v2.8.0");
        assert_eq!((super::channel("v2.8.0-algo.3"), super::channel("2.8.0")), (Some("algo"), None));
    }
}
