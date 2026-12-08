// Pictures for the window: fetched (or read from the disk), decoded off the UI thread and turned into
// textures when they arrive. A GIF keeps all its frames; the window picks the frame by time.
use super::net;
use super::session::Engine;
use super::video;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use eframe::glow::{self, HasContext};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

// Bigger pictures are shrunk: a GPU texture has a size limit (and 8K RGBA is 130 MB).
const MAX_SIDE: u32 = 4096;
const MAX_GIF_FRAMES: usize = 400;
/// All of an animation's frames together, decoded; several are decoded at once.
const MAX_GIF_BYTES: usize = 256 << 20;
// What has been loaded stays for the session, up to this many files and this much picture data (on the graphics card).
const KEEP: usize = 3000;
const KEEP_BYTES: usize = 1536 << 20;
// At most this many downloads at once, so a row of thumbnails doesn't hammer a site's image server;
// the rest wait their turn in the order they were asked for (the picture on the screen comes first).
const AT_ONCE: usize = 6;
// A bigger video isn't fetched ahead: mpv reads it from the site as it plays.
const MAX_VIDEO: u64 = 200 << 20;
/// Megabytes of pictures kept on the disk between starts, unless the settings say otherwise.
// A file of your own asked for as a thumbnail (`thumb`) is shrunk to this when it is decoded; '|' is never in a Windows path.
const THUMB: &str = "|thumb";
const THUMB_SIDE: u32 = 640;
// Textures made in one frame at most: more at once is a visible stutter.
const UPLOADS_PER_FRAME: usize = 4;

/// What a mosaic tile or thumbnail asks for: sites' thumbnails are small already; a file of your own is
/// decoded small (a camera picture would be 64 MB on the graphics card in every tile).
// ponytail: decoded again each session; a thumbnail cache on disk if opening a big folder is too slow.
pub fn thumb(url: &str) -> String {
    if url.is_empty() || net::web_url(url).is_some() || url.ends_with(THUMB) {
        url.to_string()
    } else {
        format!("{url}{THUMB}")
    }
}

pub struct Frame {
    pub texture: TextureHandle,
    pub delay: Duration,
}

pub struct Picture {
    pub frames: Vec<Frame>,
    pub size: [usize; 2],
    total: Duration,
}

impl Picture {
    /// How long the animation takes once through (zero for a still).
    pub fn length(&self) -> Duration {
        self.total
    }

    /// The frame to show `elapsed` after the picture came up (a still has one).
    pub fn frame_at(&self, elapsed: Duration) -> &Frame {
        if self.frames.len() < 2 || self.total.is_zero() {
            return &self.frames[0];
        }
        let mut t = Duration::from_nanos((elapsed.as_nanos() % self.total.as_nanos()) as u64);
        for frame in &self.frames {
            if t < frame.delay {
                return frame;
            }
            t -= frame.delay;
        }
        &self.frames[0]
    }

    pub fn next_frame_in(&self, elapsed: Duration) -> Option<Duration> {
        if self.frames.len() < 2 || self.total.is_zero() {
            return None;
        }
        let mut t = Duration::from_nanos((elapsed.as_nanos() % self.total.as_nanos()) as u64);
        for frame in &self.frames {
            if t < frame.delay {
                return Some(frame.delay - t);
            }
            t -= frame.delay;
        }
        None
    }
}

pub enum State {
    Loading,
    Ready(Picture),
    Failed(String),
    File(TempVideo),
}

/// A video fetched ahead, in the temporary folder. It goes when the cache lets go of it.
// ponytail: up to KEEP files stay until then; a limit in bytes if the temporary folder ever fills up.
pub struct TempVideo(PathBuf);

impl TempVideo {
    /// None if it is gone (a second window clears the folder when it starts).
    pub fn path(&self) -> Option<String> {
        self.0.exists().then(|| self.0.to_string_lossy().into_owned())
    }
}

impl Drop for TempVideo {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Beta (122): the screensaver keeps its videos apart, since MSG itself may be open with its own.
pub static SAVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn video_dir() -> PathBuf {
    std::env::temp_dir().join(if SAVER.load(std::sync::atomic::Ordering::Relaxed) { "MSG-saver-video" } else { "MSG-video" })
}

/// What a crash left behind goes when the program starts.
pub fn clear_video_files() {
    let _ = std::fs::remove_dir_all(video_dir());
    let _ = std::fs::create_dir_all(video_dir());
}

/// Pictures from the sites kept between starts (`diskCacheMB`, 0 = off), in the local, not roaming, data folder.
fn disk_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("MSG").join("cache")
}

pub fn disk_limit(store: &super::store::Store) -> u64 {
    let mb = store.number("diskCacheMB");
    (mb.max(0.0) as u64) << 20
}

// The file's name is the address's hash, so nothing from the site ends up in a path.
fn disk_path(url: &str) -> PathBuf {
    let mut hash = DefaultHasher::new();
    url.hash(&mut hash);
    disk_dir().join(format!("{:x}", hash.finish()))
}

/// How long a kept picture may go unused (`diskCacheDays`, 0 = no limit).
pub fn disk_max_age(store: &super::store::Store) -> Option<Duration> {
    let days = store.number("diskCacheDays");
    (days >= 1.0).then(|| Duration::from_secs(days as u64 * 86_400))
}

/// Lets the least recently used pictures go until the folder is within `limit`, and those unused for longer
/// than `max_age` (on starting, off the UI thread).
// ponytail: only when the program starts; a long session can go over the limit until the next start.
pub fn trim_disk_cache(limit: u64, max_age: Option<Duration>) {
    trim(&disk_dir(), limit, max_age);
}

fn trim(dir: &std::path::Path, limit: u64, max_age: Option<Duration>) {
    let cutoff = max_age.and_then(|age| std::time::SystemTime::now().checked_sub(age));
    let Ok(dir) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = dir
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (used, size, path) in files {
        if total <= limit && cutoff.is_none_or(|cutoff| used >= cutoff) {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

/// A site's picture from the disk if it was kept, otherwise from the site (and then kept, if there is room).
async fn get_cached(engine: &Engine, url: &str) -> Result<Vec<u8>, String> {
    let path = disk_path(url);
    if let Ok(bytes) = tokio::fs::read(&path).await {
        // Used now: it is the last to go.
        let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        return Ok(bytes);
    }
    let bytes = net::get_bytes(&engine.client, &engine.store, url).await?;
    // Beta (116): a private session keeps nothing on the disk.
    if disk_limit(&engine.store) > 0 && !engine.store.flag("betaPrivate") {
        // Written under another name first, so a file cut short (the program closed) is never read as a picture.
        let part = path.with_extension("part");
        if tokio::fs::create_dir_all(disk_dir()).await.is_ok() && tokio::fs::write(&part, &bytes).await.is_ok() {
            let _ = tokio::fs::rename(&part, &path).await;
        }
    }
    Ok(bytes)
}

/// The bytes of a picture: a site's (from the disk if kept) or a file's, censored when PuryFi censors (beta 131).
pub async fn bytes(engine: &Engine, url: &str) -> Result<Vec<u8>, String> {
    let bytes = if net::web_url(url).is_some() {
        get_cached(engine, url).await
    } else {
        tokio::fs::read(url).await.map_err(|_| "file not found".to_string())
    };
    censored(engine, bytes).await
}

/// Beta (123): a picture's bytes as a file Windows shows as the wallpaper, in `dir`: a JPEG or PNG as it is, anything
/// else (a gif's first frame, WebP …) as PNG. Two names in turn, as Windows may keep showing a file it was given
/// before; the other one goes.
pub fn wallpaper_file(dir: &std::path::Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let (ending, data) = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => ("jpg", bytes.to_vec()),
        Ok(image::ImageFormat::Png) => ("png", bytes.to_vec()),
        _ => {
            let mut png = Vec::new();
            load(bytes)?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
            ("png", png)
        }
    };
    let names = ["wallpaper-a", "wallpaper-b"];
    let old: Vec<PathBuf> = names.iter().flat_map(|n| ["jpg", "png"].map(|e| dir.join(format!("{n}.{e}")))).filter(|p| p.exists()).collect();
    let name = if old.iter().any(|p| p.file_stem().is_some_and(|s| s == names[0])) { names[1] } else { names[0] };
    let path = dir.join(format!("{name}.{ending}"));
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, data)).map_err(|e| e.to_string())?;
    for gone in old.iter().filter(|p| **p != path) {
        let _ = std::fs::remove_file(gone);
    }
    Ok(path)
}

/// Beta (123): the picture at `url` as the desktop's wallpaper (a file in MSG's local folder).
pub async fn set_wallpaper(engine: &Engine, url: &str) -> Result<(), String> {
    let bytes = bytes(engine, url).await?;
    let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("MSG");
    tokio::task::spawn_blocking(move || wallpaper_file(&dir, &bytes).and_then(|file| super::screens::set_wallpaper(&file))).await.unwrap_or_else(|_| Err("it failed".into()))
}

/// Beta (123): the wallpaper's round: a new start or a stop ends the one before.
static WALLPAPER_ROUND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Beta (123): every `wallpaperMinutes` (0: never) a random favorite picture as the wallpaper, while MSG runs.
pub fn rotate_wallpaper(engine: Engine) {
    use std::sync::atomic::Ordering::SeqCst;
    let round = WALLPAPER_ROUND.fetch_add(1, SeqCst) + 1;
    let _ = std::thread::Builder::new().name("wallpaper".into()).spawn(move || loop {
        let minutes = engine.store.number("wallpaperMinutes");
        if minutes <= 0.0 || !engine.store.flag("betaWallpaper") {
            return;
        }
        for _ in 0..(minutes * 60.0) as u64 {
            if WALLPAPER_ROUND.load(SeqCst) != round {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let favorites = engine.store.get("personalListItems").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let pictures: Vec<&str> = favorites.iter().filter(|f| f["mediaType"] != "VIDEO").filter_map(|f| f["fileUrl"].as_str()).collect();
        if let Some(url) = rand::seq::SliceRandom::choose(pictures.as_slice(), &mut rand::thread_rng()) {
            let _ = engine.rt.block_on(set_wallpaper(&engine, url));
        }
    });
}

/// Beta (131): with PuryFi censoring, a picture is shown only as it comes back from PuryFi.
async fn censored(engine: &Engine, bytes: Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    match bytes {
        Ok(bytes) if engine.store.flag("betaPuryfi") => super::puryfi::censor(bytes).await,
        other => other,
    }
}

enum Decoded {
    Frames(Vec<(ColorImage, Duration)>),
    Video(TempVideo),
}

pub struct MediaCache {
    entries: HashMap<String, (State, u64)>,
    // The downloads under way, to be called off when nobody asks for them any more.
    loading: HashMap<String, tokio::task::AbortHandle>,
    tx: Sender<(String, u64, Result<Decoded, String>)>,
    rx: Receiver<(String, u64, Result<Decoded, String>)>,
    // Raised by `clear`: what was loading before it is not taken (beta 131: it wasn't censored).
    generation: u64,
    tick: u64,
    // The tick at the last poll (the start of the last frame).
    frame: u64,
    limit: Arc<tokio::sync::Semaphore>,
    // Decodes at once: one per core, so a folder of camera pictures doesn't decode fifty at a time.
    cpu: Arc<tokio::sync::Semaphore>,
}

impl MediaCache {
    pub fn new() -> MediaCache {
        let (tx, rx) = channel();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let (limit, cpu) = (Arc::new(tokio::sync::Semaphore::new(AT_ONCE)), Arc::new(tokio::sync::Semaphore::new(cores)));
        MediaCache { entries: HashMap::new(), loading: HashMap::new(), tx, rx, generation: 0, tick: 0, frame: 0, limit, cpu }
    }

    /// Everything is loaded again when next asked for (beta 131: PuryFi's censoring turned on or off).
    pub fn clear(&mut self) {
        for (_, task) in self.loading.drain() {
            task.abort();
        }
        self.entries.clear();
        self.generation += 1;
    }

    /// What couldn't be loaded is tried again when next asked for (beta 131: PuryFi is back).
    pub fn forget_failed(&mut self) {
        self.entries.retain(|_, (state, _)| !matches!(state, State::Failed(_)));
    }

    pub fn get(&mut self, url: &str) -> Option<&State> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(url).map(|(state, used)| {
            *used = tick;
            &*state
        })
    }

    /// Starts loading `url` (an address or a file path) unless it is loading or loaded.
    pub fn request(&mut self, engine: &Engine, url: &str) {
        self.start(engine, url, false);
    }

    /// Starts fetching a video that is coming up into a temporary file (`State::File`), so it starts at once.
    pub fn request_video(&mut self, engine: &Engine, url: &str) {
        self.start(engine, url, true);
    }

    fn start(&mut self, engine: &Engine, url: &str, video: bool) {
        if url.is_empty() {
            return;
        }
        self.tick += 1;
        if let Some((_, used)) = self.entries.get_mut(url) {
            *used = self.tick;
            return;
        }
        self.entries.insert(url.to_string(), (State::Loading, self.tick));
        let key = url.to_string();
        let (tx, engine, url, limit, cpu, generation) = (self.tx.clone(), engine.clone(), url.to_string(), self.limit.clone(), self.cpu.clone(), self.generation);
        let task = engine.rt.clone().spawn(async move {
            let result = if video {
                let _turn = limit.acquire().await;
                fetch_video(&engine, &url).await
            } else {
                // A file is read only when it can be decoded, so fifty big files aren't in memory at once.
                let web = net::web_url(&url).is_some();
                let early = if web { None } else { cpu.acquire().await.ok() };
                let bytes = if web {
                    let _turn = limit.acquire().await;
                    get_cached(&engine, &url).await
                } else {
                    tokio::fs::read(url.strip_suffix(THUMB).unwrap_or(&url)).await.map_err(|_| "file not found".to_string())
                };
                let bytes = censored(&engine, bytes).await;
                let _cpu = match early {
                    Some(permit) => Some(permit),
                    None => cpu.acquire().await.ok(),
                };
                let small = url.ends_with(THUMB);
                match bytes {
                    Ok(bytes) => tokio::task::spawn_blocking(move || if small { decode_thumb(&bytes) } else { decode(&bytes) }).await.unwrap_or_else(|_| Err("decoding failed".into())),
                    Err(e) => Err(e),
                }
            };
            let _ = tx.send((url, generation, result));
            engine.wake();
        });
        self.loading.insert(key, task.abort_handle());
    }

    /// Moves what has arrived into textures, and lets the oldest go when there are too many. What the last
    /// frame drew stays, however many (a screen full of pool covers), or it would be loaded again and again.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for n in 0.. {
            if n == UPLOADS_PER_FRAME {
                // The rest wait for the next frame.
                ctx.request_repaint();
                break;
            }
            let Ok((url, generation, result)) = self.rx.try_recv() else { break };
            if generation != self.generation {
                continue;
            }
            self.loading.remove(&url);
            let state = match result {
                Ok(Decoded::Video(file)) => State::File(file),
                Ok(Decoded::Frames(decoded)) => {
                    let size = decoded[0].0.size;
                    let frames: Vec<Frame> = decoded
                        .into_iter()
                        .enumerate()
                        .map(|(i, (image, delay))| Frame { texture: ctx.load_texture(format!("{url}#{i}"), image, TextureOptions::LINEAR), delay })
                        .collect();
                    let total = frames.iter().map(|f| f.delay).sum();
                    State::Ready(Picture { frames, size, total })
                }
                Err(e) => State::Failed(e),
            };
            if let Some(entry) = self.entries.get_mut(&url) {
                entry.0 = state;
            }
        }
        // Every picture still needed is asked for on every frame. The rest (slides that went by, an old search)
        // would only hold up the one on the screen, so they are called off, in the queue or halfway down.
        let (entries, frame) = (&mut self.entries, self.frame);
        self.loading.retain(|url, task| {
            let wanted = entries.get(url).is_some_and(|(_, used)| *used > frame);
            if !wanted {
                task.abort();
                entries.remove(url);
            }
            wanted
        });
        let bytes_of = |state: &State| match state {
            State::Ready(p) => p.size[0] * p.size[1] * 4 * p.frames.len(),
            _ => 0,
        };
        let mut bytes: usize = self.entries.values().map(|(state, _)| bytes_of(state)).sum();
        if self.entries.len() > KEEP || bytes > KEEP_BYTES {
            let mut by_use: Vec<_> = self.entries.iter().filter(|(_, (_, used))| *used <= self.frame).map(|(k, (_, used))| (*used, k.clone())).collect();
            by_use.sort();
            for (_, key) in by_use {
                if self.entries.len() <= KEEP && bytes <= KEEP_BYTES {
                    break;
                }
                if let Some((state, _)) = self.entries.remove(&key) {
                    bytes -= bytes_of(&state);
                }
            }
        }
        self.frame = self.tick;
    }
}

// A shrunk picture: every texel under a window pixel, averaged. The GPU's own filter reads only the 4 nearest,
// so at under half the size it skips most of a thin line and the line comes out stair-stepped. (Mipmaps
// fix that too, but blur the picture.)
const SHRINK_SHADER: &str = "in vec2 uv;
uniform sampler2D tex;
uniform vec2 pixel;
uniform int taps;
uniform float radius;
uniform float alpha;
out vec4 color;
void main() {
    vec2 corner = vec2(uv.x, 1.0 - uv.y) - pixel * 0.5;
    vec4 sum = vec4(0.0);
    for (int y = 0; y < taps; y++)
        for (int x = 0; x < taps; x++)
            sum += texture(tex, corner + pixel * (vec2(x, y) + 0.5) / float(taps));
    vec2 size = 1.0 / pixel;
    vec2 q = abs(uv - 0.5) * size - size * 0.5 + radius;
    float cover = clamp(0.5 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius), 0.0, 1.0);
    color = sum / float(taps * taps) * alpha * cover;
}";
static SHRINK: OnceLock<Option<(glow::Program, glow::VertexArray)>> = OnceLock::new();

/// Draws a picture into `rect`, as see-through as `alpha` and with corners of `radius` points.
pub fn paint(ui: &egui::Ui, rect: egui::Rect, texture: &TextureHandle, size: [usize; 2], alpha: f32, radius: f32) {
    let texels_per_pixel = size[0] as f32 / (rect.width() * ui.ctx().pixels_per_point());
    // Not shrunk, or the shader didn't compile: egui draws it.
    if texels_per_pixel <= 1.0 || matches!(SHRINK.get(), Some(None)) {
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().add(egui::epaint::RectShape::filled(rect, radius, egui::Color32::WHITE.gamma_multiply(alpha)).with_texture(texture.id(), whole));
        return;
    }
    let (id, ctx) = (texture.id(), ui.ctx().clone());
    let callback = eframe::egui_glow::CallbackFn::new(move |info, painter| {
        let gl = painter.gl();
        let Some((program, vao)) = *SHRINK.get_or_init(|| unsafe { Some((video::quad_program(gl, SHRINK_SHADER)?, gl.create_vertex_array().ok()?)) }) else {
            return ctx.request_repaint();
        };
        let Some(texture) = painter.texture(id) else { return };
        // egui fits the viewport inside the window, which squeezes a picture that is partly outside it (the pools
        // page's bottom row): the whole rectangle is used, and the clip rectangle (scissor) cuts what is outside.
        let (r, ppp) = (info.viewport, info.pixels_per_point);
        let (w, h) = ((r.width() * ppp).round().max(1.0), (r.height() * ppp).round().max(1.0));
        let taps = (size[0] as f32 / w).max(size[1] as f32 / h).ceil().clamp(1.0, 16.0) as i32;
        unsafe {
            gl.viewport((r.left() * ppp).round() as i32, (info.screen_size_px[1] as f32 - r.bottom() * ppp).round() as i32, w as i32, h as i32);
            gl.use_program(Some(program));
            gl.bind_vertex_array(Some(vao));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.uniform_2_f32(gl.get_uniform_location(program, "pixel").as_ref(), 1.0 / w, 1.0 / h);
            gl.uniform_1_i32(gl.get_uniform_location(program, "taps").as_ref(), taps);
            gl.uniform_1_f32(gl.get_uniform_location(program, "radius").as_ref(), radius * ppp);
            gl.uniform_1_f32(gl.get_uniform_location(program, "alpha").as_ref(), alpha);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    });
    ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(callback) });
}

fn decode(bytes: &[u8]) -> Result<Decoded, String> {
    use image::AnimationDecoder;
    if image::guess_format(bytes).is_ok_and(|f| f == image::ImageFormat::Gif) {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let (mut frames, mut size) = (vec![], 0);
        // A long or big animation stops at the limit: every frame is kept decoded.
        for frame in decoder.into_frames().take(MAX_GIF_FRAMES) {
            let frame = frame.map_err(|e| e.to_string())?;
            let (n, d) = frame.delay().numer_denom_ms();
            // Browsers treat 0 and 10 ms as 100 ms.
            let ms = if d == 0 || n / d <= 10 { 100 } else { n / d };
            let image = to_color(shrink(image::DynamicImage::ImageRgba8(frame.into_buffer())));
            size += image.pixels.len() * 4;
            if size > MAX_GIF_BYTES && !frames.is_empty() {
                break;
            }
            frames.push((image, Duration::from_millis(ms as u64)));
        }
        if !frames.is_empty() {
            return Ok(Decoded::Frames(frames));
        }
    }
    Ok(Decoded::Frames(vec![(to_color(shrink(load(bytes)?)), Duration::ZERO)]))
}

/// A still picture in any format MSG knows: the image crate's, JPEG XL (jxl-oxide) and, through Windows (WIC),
/// AVIF and whatever else Windows has a decoder for (IDEAS.md 54).
pub fn load(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    if let Ok(image) = image::load_from_memory(bytes) {
        return Ok(image);
    }
    // A bare codestream starts FF 0A, the container with its box "JXL ".
    if bytes.starts_with(&[0xFF, 0x0A]) || bytes.get(4..8) == Some(b"JXL ") {
        let decoder = jxl_oxide::integration::JxlDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        return image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string());
    }
    wic(bytes).map_err(|_| match bytes.get(4..12) {
        Some(b"ftypavif" | b"ftypavis") => "AVIF needs Windows' AV1 Video Extension".to_string(),
        _ => "not a picture".to_string(),
    })
}

fn wic(bytes: &[u8]) -> windows::core::Result<image::DynamicImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    // SAFETY: plain COM calls; the stream reads `bytes` only while they live here. A thread already in another
    // apartment (CoInitializeEx fails) can still create the in-process factory.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let rgba = factory.CreateFormatConverter()?;
        rgba.Initialize(&frame, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0, 0);
        rgba.GetSize(&mut w, &mut h)?;
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        rgba.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok(image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, pixels).ok_or_else(windows::core::Error::empty)?))
    }
}

// A thumbnail of a file: the first frame, at most THUMB_SIDE on its longer side.
fn decode_thumb(bytes: &[u8]) -> Result<Decoded, String> {
    let image = load(bytes)?;
    let image = if image.width() > THUMB_SIDE || image.height() > THUMB_SIDE { image.thumbnail(THUMB_SIDE, THUMB_SIDE) } else { image };
    Ok(Decoded::Frames(vec![(to_color(image), Duration::ZERO)]))
}

// The file's name is the address's hash, so nothing from the site ends up in a path.
async fn fetch_video(engine: &Engine, url: &str) -> Result<Decoded, String> {
    let response = net::get(&engine.client, &engine.store, url, Duration::from_secs(120)).await?;
    let bytes = net::read_at_most(response, MAX_VIDEO).await?;
    let mut hash = DefaultHasher::new();
    url.hash(&mut hash);
    let path = video_dir().join(format!("{:x}", hash.finish()));
    tokio::fs::write(&path, &bytes).await.map_err(|_| "couldn't save".to_string())?;
    Ok(Decoded::Video(TempVideo(path)))
}

fn shrink(image: image::DynamicImage) -> image::DynamicImage {
    if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        image.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        image
    }
}

fn to_color(image: image::DynamicImage) -> ColorImage {
    let rgba = image.into_rgba8();
    ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_file_windows_can_show() {
        let dir = std::env::temp_dir().join(format!("msg-wallpaper-test-{}", std::process::id()));
        let picture = image::DynamicImage::new_rgb8(4, 3);
        let encoded = |format| {
            let mut bytes = Vec::new();
            picture.write_to(&mut std::io::Cursor::new(&mut bytes), format).unwrap();
            bytes
        };
        // A PNG as it is; the next one (a gif) takes the other name, as PNG, and the first one goes.
        let first = wallpaper_file(&dir, &encoded(image::ImageFormat::Png)).unwrap();
        assert!(first.ends_with("wallpaper-a.png"));
        let second = wallpaper_file(&dir, &encoded(image::ImageFormat::Gif)).unwrap();
        assert!(second.ends_with("wallpaper-b.png") && !first.exists());
        assert_eq!(image::open(&second).unwrap().width(), 4);
        let third = wallpaper_file(&dir, &encoded(image::ImageFormat::Jpeg)).unwrap();
        assert!(third.ends_with("wallpaper-a.jpg") && !second.exists());
        assert!(wallpaper_file(&dir, b"<html>").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn jpeg_xl_and_avif_are_decoded() {
        // 40×30 frames of ffmpeg's testsrc (libjxl, libaom). AVIF goes through Windows and needs the AV1 Video Extension,
        // which CI's Windows doesn't have: there it must say so instead.
        for bytes in [&include_bytes!("../tests/pictures/t.jxl")[..], &include_bytes!("../tests/pictures/t.avif")[..]] {
            let picture = match load(bytes) {
                Err(e) if e == "AVIF needs Windows' AV1 Video Extension" => continue,
                result => result.unwrap().into_rgba8(),
            };
            assert_eq!(picture.dimensions(), (40, 30));
            assert!(picture.pixels().any(|p| p != picture.get_pixel(0, 0)), "a blank picture");
        }
        assert_eq!(load(b"not a picture at all").unwrap_err(), "not a picture");
    }

    #[test]
    fn own_files_are_decoded_small() {
        assert_eq!(thumb("https://e621.net/a.jpg"), "https://e621.net/a.jpg");
        assert_eq!(thumb(r"C:\p\a.jpg"), r"C:\p\a.jpg|thumb");
        assert_eq!(thumb(&thumb(r"C:\p\a.jpg")), r"C:\p\a.jpg|thumb");
        let mut png = vec![];
        image::DynamicImage::new_rgb8(2000, 1000).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let Ok(Decoded::Frames(frames)) = decode_thumb(&png) else { panic!() };
        assert_eq!(frames[0].0.size, [THUMB_SIDE as usize, THUMB_SIDE as usize / 2]);
    }

    #[test]
    fn the_disk_cache_lets_the_oldest_go() {
        let dir = std::env::temp_dir().join("msg-native-test-cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new) = (dir.join("old"), dir.join("new"));
        std::fs::write(&old, [0u8; 100]).unwrap();
        std::fs::write(&new, [0u8; 100]).unwrap();
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(hour_ago).unwrap();
        trim(&dir, 150, None);
        assert!(!old.exists() && new.exists());
        // Within the size limit, but unused for longer than allowed.
        std::fs::write(&old, [0u8; 10]).unwrap();
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(hour_ago).unwrap();
        trim(&dir, 1000, Some(Duration::from_secs(60)));
        assert!(!old.exists() && new.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_video_file_goes_with_its_entry() {
        let path = std::env::temp_dir().join("msg-native-test-video");
        std::fs::write(&path, b"x").unwrap();
        let video = TempVideo(path.clone());
        assert_eq!(video.path().as_deref(), path.to_str());
        drop(video);
        assert!(!path.exists());
    }

    #[test]
    fn a_download_nobody_asks_for_is_called_off() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut cache = MediaCache::new();
        let (passed, wanted) = (rt.spawn(std::future::pending::<()>()), rt.spawn(std::future::pending::<()>()));
        cache.entries.insert("passed".into(), (State::Loading, 1));
        cache.entries.insert("wanted".into(), (State::Loading, 2));
        cache.loading.insert("passed".into(), passed.abort_handle());
        cache.loading.insert("wanted".into(), wanted.abort_handle());
        cache.frame = 1; // The last frame asked for "wanted" only.
        cache.poll(&egui::Context::default());
        assert!(rt.block_on(passed).unwrap_err().is_cancelled());
        assert!(!wanted.is_finished());
        assert!(cache.entries.contains_key("wanted") && !cache.entries.contains_key("passed"));
    }
}
