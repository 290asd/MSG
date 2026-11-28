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

/// Whether the release `tag` (v1.2.3) is newer than `current` (1.2.3). A tag of another form never is.
fn newer(tag: &str, current: &str) -> bool {
    let parse = |v: &str| v.trim_start_matches('v').split('.').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    matches!((parse(tag), parse(current)), (Some(a), Some(b)) if a > b)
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

/// The newest release's address and where its files are; MSG_RELEASES points a test at a server of its own.
fn releases() -> (String, String) {
    match std::env::var("MSG_RELEASES") {
        Ok(base) => (format!("{base}/latest"), format!("{base}/")),
        Err(_) => (format!("https://api.github.com/repos/{REPO}/releases/latest"), format!("https://github.com/{REPO}/releases/download/")),
    }
}

/// The newest release, if GitHub answers (no answer is no error: the next start asks again).
async fn latest(engine: &Engine) -> Option<Value> {
    let text = net::get_text(&engine.client, &engine.store, &releases().0).await.ok()?;
    serde_json::from_str(&text).ok()
}

/// A file of the release, checked against the .sha256 beside it. Nothing when the release doesn't have both
/// (a release gets its files a moment after it is made).
async fn fetch(engine: &Engine, release: &Value, name: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
    let download = releases().1;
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
    let Some(release) = latest(engine).await else { return Ok(None) };
    let tag = release["tag_name"].as_str().unwrap_or("");
    if !newer(tag, current) {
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
        let Some(release) = latest(&engine).await else { return };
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
    #[test]
    fn only_a_newer_release_is_taken() {
        assert!(super::newer("v2.6.5", "2.6.4") && super::newer("v2.10.0", "2.9.9") && super::newer("v3.0.0", "2.6.4"));
        for tag in ["v2.6.4", "v2.6.3", "v2.7.0-beta", ""] {
            assert!(!super::newer(tag, "2.6.4"), "{tag}");
        }
    }
}
