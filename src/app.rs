// The window: search bar, the picture, the controls, the tags and the thumbnails. The state of the
// slideshow lives here; the settings and pools pages are in settings_ui.rs.
use super::downloads::{self, Downloader};
use super::favorites::{self, Favorites};
use super::glass;
use super::hydrus;
use super::logo;
use super::hotkeys::{self, Hotkeys};
use super::theme::{self, icon, tok};
use super::media::{self, MediaCache, State};
use super::session::{self, Engine, Msg, Search};
use super::settings_ui::masonry;
use super::sites::{self, Site};
use super::video::Player;
use super::slide::{MediaType, Slide};
use crate::store::Store;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use raw_window_handle::HasWindowHandle;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How many of the next slides are loaded ahead (their thumbnails, and the first few pictures).
const AHEAD: usize = 12;
const BEHIND: usize = 3;
/// How many pictures that can't be loaded are passed over in a row before the slideshow stops on one.
const SKIP_RUN: u32 = 20;
/// The drawer's "Similar posts" link (beta), which asks e621 first instead of searching.
const SIMILAR: &str = "msg:similar";
/// A drawer link to the artist page of the name after it (beta 29).
const ARTIST: &str = "msg:artist:";
/// How long a removal from the favorites waits for the second press.
const UNFAVE_WAIT: Duration = Duration::from_secs(4);
/// How long (seconds) the player stays after the pointer stops.
const CHROME_SECS: f32 = 2.5;
/// The drawer of the slideshow: its width, the room it takes when pinned, and how near the window's edge opens it.
const DRAWER_W: f32 = 280.0;
const DRAWER_SPACE: f32 = DRAWER_W + RAIL_MARGIN * 2.0;
const DRAWER_EDGE: f32 = 10.0;
/// The width of the rail on the pages, its distance from the window's edge, and the room it takes.
const RAIL_W: f32 = 72.0;
const RAIL_MARGIN: f32 = 6.0;
const RAIL_SPACE: f32 = RAIL_W + RAIL_MARGIN * 2.0;
/// Where a page's content starts, below the toolbar floating over it.
pub const TOP_INSET: f32 = 60.0;
/// How long the reading list is kept to come back to, before Home reads it again.
const HOME_KEEP: Duration = Duration::from_secs(600);
/// The Hottest front page's search, the period after it (`sites::site_query` makes it each site's age filter).
const HOT_QUERY: &str = "order:score hot:";
/// The front page's forms in the order of the switch and the setting.
pub const FRONT_PAGES: [&str; 3] = ["reading", "hot", "search"];
/// Beta (56): the history's search: the posts looked at last, a list of its own.
pub const HISTORY: &str = "msg:history";
/// How long typing has to pause before the sites are asked for tags.
const SUGGEST_WAIT: Duration = Duration::from_millis(180);
/// The player's address for a mosaic tile's muted preview (see `sync_video`).
pub const PREVIEW: &str = "preview|";

/// The search box's list: tags for the word being typed, or the earlier searches.
#[derive(Default)]
struct Suggest {
    tags: Vec<(String, u64)>,
    picked: Option<usize>,
    /// Which typing the answers have to be for.
    token: u64,
    /// The word waiting for the typing to pause, and since when.
    waiting: Option<(String, Instant)>,
    history: bool,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Mode {
    #[default]
    Slideshow,
    Favorites,
}

/// A screen as far as Esc is concerned: the pages up and the search under them.
#[derive(Clone, PartialEq, Default)]
struct Screen {
    mode: Mode,
    settings: bool,
    pools: bool,
    mosaic: bool,
    reading_list: bool,
    search: Option<String>,
}

/// Two fingers to the right on the touchpad pull the page aside, and letting go far or fast enough goes back.
#[derive(Default)]
struct Swipe {
    /// How far the page is pulled, in points.
    x: f32,
    /// Points per second, smoothed: a quick flick goes back from a short distance.
    speed: f32,
    last: Option<Instant>,
    /// Let go: when, from where, and whether it goes back (or springs home).
    out: Option<(Instant, f32, bool)>,
    /// After letting go the touchpad's coasting is not a new swipe.
    spent: bool,
    /// A picture of each screen that can be gone back to, shown under the page while it is pulled.
    snaps: Vec<(Screen, egui::TextureHandle)>,
    /// The screen the pictures are being taken of, since when, and when the next is due.
    seen: Screen,
    arrived: Option<Instant>,
    due: Option<Instant>,
    /// Gone back: the picture fades into the live page.
    handoff: Option<Instant>,
}

/// The touchpad now and then puts one event the wrong way round in the middle of a flick (+3.3 between -2.8
/// and -2.3 in the recorded gestures), and on the pages egui scrolls back with it. Such an event is held: the
/// next one going its way lets both through, one going the old way drops it. A mouse's whole notches pass.
/// Windows' coasting after the fingers lift comes as events every 25 ms (the fingers' come every 8 ms), or
/// gathered into bigger ones every 42 or 83 ms (-16.6 lines), and sometimes about 0.3 s late in one big
/// event and a trickle, when the touch has ended and the page stopped; that is dropped.
#[derive(Default)]
struct Spike {
    dir: f32,
    /// The last touchpad event.
    last: Option<Instant>,
    held: Option<egui::Event>,
    /// When late coasting was dropped: the trickle after it goes too.
    late: Option<Instant>,
    /// Lines come in but not yet passed on, how fast they go out, and how fast they went last (lines per second).
    owed: f32,
    rate: f32,
    speed: f32,
    frame: Option<Instant>,
}

/// No touchpad event for this long: the touch has ended (Windows' gathered coasting comes up to 84 ms apart).
const LIFT: Duration = Duration::from_millis(120);
/// The page speeds up at most this much every 8 ms (from `START_SPEED` lines per second), so a big event after
/// small ones, like the first of a touch or of Windows' coasting (+7.5 lines 9 ms after +1.0), is let out over
/// a few frames instead of in one.
const SPEED_UP: f32 = 1.25;
const START_SPEED: f32 = 125.0;

/// A touchpad event of this many lines or more after a pause of `LATE_AFTER` is Windows' late coasting: the
/// first of a new touch stays under 6.
const LATE_LINES: f32 = 6.0;
const LATE_AFTER: Duration = Duration::from_millis(150);

fn held_y(event: &egui::Event) -> f32 {
    if let egui::Event::MouseWheel { delta, .. } = event { delta.y } else { 0.0 }
}

/// A wheel event that only tells egui the fingers went down or came up.
fn touch(phase: egui::TouchPhase) -> egui::Event {
    egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::ZERO, phase, modifiers: egui::Modifiers::NONE }
}

impl Spike {
    /// The touch is framed by Start and End, so egui moves the page by what it is given, as for a Mac's
    /// trackpad; otherwise it eases the events in like a wheel's notches, falls behind a quick flick and
    /// catches up with a jump. What comes in is given out evenly over as long as it took to come, so the page
    /// moves on every frame and not in steps of 25 ms while Windows coasts. Returns when to look again.
    fn filter(&mut self, events: &mut Vec<egui::Event>, now: Instant) -> Option<Duration> {
        let dt = self.frame.map_or(1.0 / 60.0, |t| (now - t).as_secs_f32().min(0.05));
        self.frame = Some(now);
        let since = self.last.map(|t| now - t);
        let mut out = Vec::with_capacity(events.len() + 2);
        let mut moved = 0.0;
        for event in events.drain(..) {
            let egui::Event::MouseWheel { delta, modifiers, .. } = &event else {
                out.push(event);
                continue;
            };
            // Windows tells a mouse's notch as a whole line and a touchpad in fractions, but now and then those
            // come out whole too (+1.000 in the log).
            if modifiers.any() || delta.x != 0.0 || (delta.y.fract() == 0.0 && self.last.is_none()) {
                out.push(event);
                continue;
            }
            let (y, sign) = (delta.y, delta.y.signum());
            let paused = since.is_none_or(|s| s >= LATE_AFTER);
            if paused && y.abs() >= LATE_LINES {
                self.late = Some(now);
                continue;
            }
            if y.abs() < 0.5 && self.late.is_some_and(|t| now - t < Duration::from_millis(500)) {
                continue;
            }
            self.late = None;
            if self.last.replace(now).is_none() {
                out.push(touch(egui::TouchPhase::Start));
            }
            match self.held.take() {
                Some(held) if sign != self.dir => {
                    moved += held_y(&held) + y;
                    self.dir = sign;
                }
                Some(_) => moved += y,
                None if self.dir != 0.0 && sign != self.dir => self.held = Some(event),
                None => {
                    self.dir = sign;
                    moved += y;
                }
            }
        }
        if moved != 0.0 {
            // Half as long again, so the next events come before these have all gone out (they come 8–9 ms
            // apart and frames every 8 ms or so, and a frame with nothing would be a stutter).
            let span = since.map_or(1.0 / 60.0, |s| 1.5 * s.as_secs_f32()).clamp(0.004, 0.1);
            self.owed += moved;
            self.rate = self.owed / span;
        }
        if self.owed != 0.0 {
            let step = if (self.rate * dt).abs() >= self.owed.abs() { self.owed } else { self.rate * dt };
            let most = (self.speed * SPEED_UP.powf(dt / 0.008)).max(START_SPEED) * dt;
            let step = step.clamp(-most, most);
            self.speed = step.abs() / dt.max(0.001);
            self.owed -= step;
            out.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, step), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE });
        }
        if self.owed == 0.0 && self.last.is_some_and(|t| now - t >= LIFT) {
            *self = Spike { frame: self.frame, late: self.late, ..Spike::default() };
            out.push(touch(egui::TouchPhase::End));
        }
        *events = out;
        if self.owed != 0.0 {
            Some(Duration::ZERO)
        } else {
            self.last.map(|_| LIFT)
        }
    }
}

/// The space between slides in the strip.
const ROLL_GAP: f32 = 24.0;

/// Windows tells a touchpad's horizontal scrolling in wheel lines; Chrome also takes a line as 100 px.
// ponytail: fixed ratio, measure on the touchpad if the page drifts from the fingers.
const SWIPE_POINTS_PER_LINE: f32 = 100.0;
/// No touchpad event for this long means the fingers are off (Windows tells no end).
const SWIPE_GAP: Duration = Duration::from_millis(120);

/// A search put aside when another took its place, and the slide it was on.
type Left = (Search, usize);

/// Follows the screen: the one left goes on the stack, except that closing a page with its own button is a step back.
fn note<T>(back: &mut Vec<(Screen, Option<T>)>, here: &mut Screen, now: Screen, replaced: Option<T>) {
    if now == *here {
        return;
    }
    let was = std::mem::replace(here, now);
    if replaced.is_none() && back.last().is_some_and(|(s, _)| s == here) {
        back.pop();
    } else {
        back.push((was, replaced));
        // Each step can hold a whole search: the oldest are forgotten.
        const STEPS: usize = 30;
        if back.len() > STEPS {
            back.remove(0);
        }
    }
}

/// The slideshow's zoom: the picture `z` times its usual size, moved `offset` from the middle.
/// It belongs to one picture (`url`) and starts over with the next.
struct Zoom {
    url: String,
    z: f32,
    offset: Vec2,
}

impl Zoom {
    fn new(url: String) -> Zoom {
        Zoom { url, z: 1.0, offset: Vec2::ZERO }
    }
}

/// The picture being shown and the one it is fading in over.
struct OnScreen {
    url: String,
    rect: egui::Rect,
    was: String,
    was_rect: egui::Rect,
    at: Option<Instant>,
    /// Whose picture it is: its thumbnail giving way to it is no change of slide.
    post: (String, String),
    /// Beta (32): how the change goes, and whether to the next one.
    style: &'static str,
    forward: bool,
}

impl Default for OnScreen {
    fn default() -> OnScreen {
        OnScreen { url: String::new(), rect: egui::Rect::NOTHING, was: String::new(), was_rect: egui::Rect::NOTHING, at: None, post: Default::default(), style: "fade", forward: true }
    }
}

/// Beta (130): the slideshow's window on another screen: whether it was put there yet, whether it was closed (until
/// the switch is turned on again), and the list and slide the mosaic here followed last.
#[derive(Default)]
pub struct SecondScreen {
    pub placed: bool,
    pub closed: bool,
    pub followed: Option<(usize, u64, usize)>,
}

/// Beta (29): the artist whose page is open (their search on their site), and their own pages once the site tells.
#[derive(Clone)]
pub struct ArtistPage {
    pub site: Site,
    pub name: String,
    pub links: Vec<String>,
}

/// The artist page's best posts: the same search, best first.
pub fn best_of(name: &str) -> String {
    format!("{name} order:score")
}

/// Beta (120): the command palette open: what is typed, the row picked, and whether the box has had the focus.
#[derive(Default)]
struct Palette {
    text: String,
    picked: usize,
    focused: bool,
}

/// What a row of the palette does.
#[derive(Clone)]
enum Command {
    Act(&'static str),
    Tab(&'static str),
    Saved(usize),
    Search(String),
}

/// Beta (32): the ways a picture comes in (Settings › Beta). The user kept these two of the seven tried.
pub const TRANSITIONS: [(&str, &str); 2] = [("fade", "Fade"), ("slide", "Slide")];

/// Beta (33): how a still moves while it is shown, and "mixed" that takes one for each picture.
pub const KEN_BURNS: [(&str, &str); 4] = [("in", "Zoom in"), ("out", "Zoom out"), ("pan", "Pan"), ("mixed", "Mixed")];

/// Beta (38): the ways a picture is fitted to the window.
pub const FIT_MODES: [(&str, &str); 6] = [("fit", "Fit"), ("fill", "Fill"), ("width", "Width"), ("height", "Height"), ("own", "Own size"), ("smaller", "Not larger")];

/// Beta (32): where and how the picture before and the new one are drawn `k` (0–1) into a change: (place, alpha,
/// clip) each. `forward`: to the next one, so the new one comes from the right.
fn transition(style: &str, k: f32, forward: bool, was: egui::Rect, now: egui::Rect, area: egui::Rect) -> [(egui::Rect, f32, egui::Rect); 2] {
    // Fast from the start and settling at the end, so a change feels at once.
    let e = 1.0 - (1.0 - k).powi(3);
    let side = if forward { area.width() } else { -area.width() };
    match style {
        "slide" => [(was.translate(Vec2::new(-side * e, 0.0)), 1.0, area), (now.translate(Vec2::new(side * (1.0 - e), 0.0)), 1.0, area)],
        // The old one stays nearly whole until the new one covers it: no dip towards the background halfway.
        _ => [(was, 1.0 - k * k * k, area), (now, k, area)],
    }
}

/// Beta (92): a band from `x0` to `x1` down `rect`, its colour going from `c0` to `c1`.
fn shade(painter: &egui::Painter, rect: egui::Rect, (x0, c0): (f32, Color32), (x1, c1): (f32, Color32)) {
    let mut mesh = egui::Mesh::default();
    for (x, y, c) in [(x0, rect.top(), c0), (x1, rect.top(), c1), (x1, rect.bottom(), c1), (x0, rect.bottom(), c0)] {
        mesh.colored_vertex(egui::pos2(x, y), c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// Beta (92): where a page being turned `e` (0–1) of the way is folded, and where its folded-over back ends:
/// the fold goes from its outer edge (`far`) to the inner one (`near`), and the flap is as wide as what is turned.
fn page_fold(near: f32, far: f32, e: f32) -> (f32, f32) {
    let fold = far + (near - far) * e;
    let flap = 2.0 * fold - far;
    (fold, if far > near { flap.max(near) } else { flap.min(near) })
}

/// The slide's clock going again after a pause that began at `stopped`: it goes on from where it stood (from
/// nothing, for a slide that came while paused).
fn resumed(shown: Instant, stopped: Instant, now: Instant) -> Instant {
    now - stopped.saturating_duration_since(shown)
}

/// Beta (33): a still `t` (0–1) of the way through its slow move: in, out or across, in a direction of its own
/// (`seed`). Mixed, or none chosen: one of the three for each picture.
fn ken_burns(place: egui::Rect, style: &str, t: f32, seed: u64) -> egui::Rect {
    let style = match style {
        "in" | "out" | "pan" => style,
        _ => ["in", "out", "pan"][(seed % 3) as usize],
    };
    let angle = ((seed / 3) % 360) as f32 * std::f32::consts::TAU / 360.0;
    let drift = Vec2::new(angle.cos(), angle.sin()) * place.size() * 0.05;
    let (scale, shift) = match style {
        "out" => (1.12 - 0.12 * t, drift * (1.0 - t)),
        "pan" => (1.12, drift * (2.0 * t - 1.0)),
        _ => (1.0 + 0.12 * t, drift * t),
    };
    egui::Rect::from_center_size(place.center() + shift, place.size() * scale)
}

/// What a backup file is opened for (Downloads & storage, the welcome page).
#[derive(Clone, Copy)]
pub enum Unlock {
    /// In place of the settings and favorites.
    Restore,
    /// An encrypted file saved open where the user chooses.
    Open,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Appearance,
    Home,
    Search,
    Filtering,
    Slideshow,
    Sites,
    Favorites,
    Storage,
    Hotkeys,
    Beta,
    About,
}

pub struct App {
    /// Kept only so the runtime lives as long as the window; the work goes through `engine.rt`.
    _rt: tokio::runtime::Runtime,
    pub engine: Engine,
    pub store: Arc<Store>,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub downloader: Downloader,

    pub search: Option<Search>,
    generation: u64,
    pub query: String,
    pub mode: Mode,
    pub fav: Favorites,
    pub fav_filter_box: String,
    /// Beta (122): running as the screensaver: since when, and where the pointer was (a move ends it).
    saver: Option<(Instant, Option<egui::Pos2>)>,
    /// Beta (126): presenting, and whether the window was in fullscreen before.
    presenting: Option<bool>,
    /// Beta (130): the mosaic on another screen.
    pub second: SecondScreen,
    /// Beta (29): the artist page last opened.
    artist: Option<ArtistPage>,
    /// Beta (120): the command palette, while it is open.
    palette: Option<Palette>,
    /// Beta (83): the user's e621 sets as pools page cards, once asked for (empty while they are on their way).
    pub e621_sets: Option<Vec<Value>>,
    /// Beta (94): the pools page shows e621's pools instead of the saved ones; the query asked last and the cards
    /// that came for it.
    pub browse_pools: bool,
    pub browse_asked: String,
    pub browsed: (String, Vec<Value>),
    /// Beta (83): the user's own and kept e621 sets (id, name) for the side panel, and which of them each post is in.
    my_sets: Option<Vec<(u64, String)>>,
    post_sets: HashMap<String, Vec<u64>>,
    /// Beta (131): PuryFi's state as last seen.
    puryfi_seen: super::puryfi::Status,
    /// Beta (55, 56): what has been looked at in the slideshow, when it was last changed (it is written now and then),
    /// and the slide noted last.
    pub viewed: super::viewed::Viewed,
    viewed_changed: Option<Instant>,
    noted: Option<(String, String)>,
    /// Beta (82): the collection the favorites are shown of, and the name being written for a new one.
    pub fav_collection: Option<String>,
    pub collection_box: String,
    /// Beta (86): only the favorites deleted on their site are shown.
    pub fav_deleted_only: bool,
    /// Counts the times the favorites list was made anew: its mosaic then starts from the top.
    pub fav_view: u64,
    /// Beta (26): how many periods before the last one Hottest shows (0 = the last day, week …).
    hot_back: i64,
    cur: [usize; 2],
    pub media: MediaCache,
    pub copies: HashMap<String, String>,
    pub hotkeys: Hotkeys,

    pub playing: bool,
    shown_at: Option<Instant>,
    /// Since when the slideshow has been paused: the slide's clock stands meanwhile (slide_clock).
    clock_stopped: Option<Instant>,
    shown_index: Option<(Mode, usize)>,
    /// e621 posts whose tag categories have been asked for (favorites::fetch_tag_groups).
    tags_asked: HashSet<String>,
    /// The mosaic tile under the pointer, for its tag categories.
    pub hovered_post: Option<Slide>,
    pub show_tags: bool,
    pub show_controls: bool,
    pub show_settings: bool,
    /// The welcome page of the first start, over everything until it is closed.
    pub onboarding: bool,
    /// Beta (115): the PIN is asked before anything is shown.
    pub locked: bool,
    pub tab: Tab,
    pub show_pools: bool,
    /// The mosaic page over the slideshow, and whether `search` is the reading list's.
    pub show_mosaic: bool,
    pub reading_list: bool,
    /// Just back from the slideshow: the mosaic brings up the post it was on.
    pub mosaic_seek: bool,
    /// The screens left behind, for Esc, with the search when the next screen replaced it.
    // ponytail: no cap; a kept search is only its posts' details (the pictures are in `media`). Cap it if a session's memory grows.
    back: Vec<(Screen, Option<Left>)>,
    here: Screen,
    replaced: Option<Left>,
    pub notices: Vec<(String, Instant)>,
    /// The favorite (its file) that ♥ was pressed on once while browsing the favorites, and when.
    unfave: Option<(String, Instant)>,
    pub progress: String,
    /// Beta (18): the list pasted under Home › Follow many at once, and the names in it that e621 didn't know
    /// (following them again follows them anyway).
    pub follow_box: String,
    pub follow_unknown: Vec<String>,
    /// Beta (19): the word Home › Following is narrowed to.
    pub follow_find: String,
    /// Beta (85): the favorites removed at once, and where they were (in the list, in the view), for putting back.
    removed: Vec<(Slide, (usize, usize))>,
    /// Beta (124): the favorites in numbers, made again when their count changes.
    pub stats: Option<(usize, Arc<favorites::Stats>)>,
    /// Beta (43): the posts' notes, once asked (an empty list until they come, or when there are none).
    notes: HashMap<(String, String), Vec<session::Note>>,
    /// Beta (31): the saved pools' page counts on e621 now, asked once when the pools page is first opened.
    pub pool_counts: HashMap<u64, usize>,
    /// Beta (93): a saved pool opened at its place: (pool, the post read last), until the post is in the list.
    pub resume_pool: Option<(u64, Value)>,
    pub pool_counts_asked: bool,
    pub recording: Option<(String, usize)>,
    suggest: Suggest,
    /// The reading list as it was left (and the slide it was on), so that Home is there at once.
    home_kept: Option<(Search, usize, Instant)>,
    /// Smooth scrolling's distance towards the next slide.
    wheel: f32,
    /// The slides as a strip under two fingers (with animations on).
    roll: crate::roll::Roll,
    swipe: Swipe,
    spike: Spike,
    /// Where the player is (nothing while hidden), whether the drawer is out, and the test script's order to keep it out.
    player_rect: egui::Rect,
    drawer_open: bool,
    drawer_forced: bool,
    /// Swiped out with two fingers to the left; the back swipe (or Esc) puts it away.
    drawer_swiped: bool,
    on_screen: OnScreen,
    zoom: Zoom,
    /// When the screen last changed, for the fade between pages.
    changed_at: Option<Instant>,
    /// The window for Windows' title bar, and the theme it was last painted for.
    window: Option<isize>,
    title_theme: Option<egui::Theme>,
    /// Height ÷ width of pictures whose site doesn't say (your folders), by file.
    pub ratios: HashMap<String, f32>,
    /// The picture blurred behind everything, the one before it, and when it changed.
    ambient: (String, String, Instant),
    pub pool_filter: String,
    pub video: Option<Player>,
    /// Beta (46): the slideshow's video speed, from [ and ], until MSG closes (previews play at 1×).
    video_speed: f64,
    /// The mosaic's gif or video under the pointer (its file) and since when; the video is played in its tile,
    /// muted, by the slideshow's player (`preview_video`, read by `tick` on the next frame).
    pub hover_motion: Option<(String, f64)>,
    pub preview_video: Option<String>,
    /// The saved searches' and the history's covers by `sites|tags`; each is asked once, when its card is on the screen.
    pub covers: HashMap<String, Slide>,
    pub covers_asked: std::collections::HashSet<String>,
    /// The first card's key, for the picture under the window.
    first_cover: String,
    pub video_error: Option<String>,
    /// Makes the video player (again, after libmpv was fetched).
    make_player: Option<Box<dyn Fn() -> Result<Player, String>>>,
    /// A backup file that needs its key typed: what to do with it once it opens, and the key typed so far.
    pub unlock: Option<(std::path::PathBuf, Unlock, String)>,
    /// The sound devices last seen and when (guard_audio); the sound is off since they changed; the warning shown.
    audio_devices: Option<String>,
    audio_checked: Option<Instant>,
    sound_cut: bool,
    alert: Option<String>,
    /// The way the last move went (1 or -1): a picture that can't be loaded is passed over the same way.
    step: i64,
    /// Beta (41): the next page of the pool is on the screen beside this one, so a move goes two pages.
    spread: bool,
    /// Pictures passed over in a row (tick, SKIP_RUN).
    skipped: u32,
    // Testing aid: MSG_SHOT=<png> takes a screenshot after MSG_SHOT_AFTER seconds (default 12) and quits; MSG_SEARCH=<tags> searches at start.
    hook: Option<(std::path::PathBuf, Instant, bool)>,
    // MSG_SCRIPT="18:shot=a,19:next,21:prev,24:shot=b,26:quit" does these at those seconds (shots go to MSG_SHOT_DIR).
    script: Option<(Instant, Vec<(f64, String)>)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, rt: tokio::runtime::Runtime, store: Arc<Store>, saver: bool) -> App {
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        // Beta (103): the proxy is read once, so a change takes effect at the next start.
        if let Some(proxy) = store.string("proxyUrl").map(|p| p.trim().to_string()).filter(|p| store.flag("betaProxy") && super::net::web_url(p).is_some()) {
            let _ = super::net::PROXY.set(proxy);
        }
        let engine = Engine { rt: rt.handle().clone(), client: super::net::client(), store: store.clone(), wake: Arc::new(move || ctx.request_repaint()) };
        // Beta (98): the sites added in the settings.
        sites::set_custom(&store.get("customSites").and_then(|v| v.as_array().cloned()).unwrap_or_default());
        // Beta (131): MSG listens for PuryFi from the start, so no picture is shown before it censors.
        if store.flag("betaPuryfi") {
            super::puryfi::start(store.number("puryfiPort") as u16, engine.wake.clone());
        }
        let downloader = Downloader::new(engine.clone(), tx.clone());
        // A test run with a search goes straight to it.
        let onboarding = store.first_run && std::env::var_os("MSG_SEARCH").is_none();
        let mut app = App {
            _rt: rt,
            engine,
            fav: Favorites::load(&store),
            hotkeys: Hotkeys::load(&store),
            copies: HashMap::new(),
            store,
            tx,
            rx,
            downloader,
            search: None,
            generation: 0,
            query: String::new(),
            mode: Mode::Slideshow,
            fav_filter_box: String::new(),
            saver: None,
            presenting: None,
            second: SecondScreen::default(),
            artist: None,
            palette: None,
            e621_sets: None,
            browse_pools: false,
            browse_asked: String::new(),
            browsed: (String::new(), vec![]),
            my_sets: None,
            post_sets: HashMap::new(),
            puryfi_seen: super::puryfi::Status::Off,
            viewed: super::viewed::Viewed::load(),
            viewed_changed: None,
            noted: None,
            fav_collection: None,
            collection_box: String::new(),
            fav_deleted_only: false,
            fav_view: 0,
            hot_back: 0,
            cur: [0, 0],
            media: MediaCache::new(),
            playing: false,
            shown_at: None,
            clock_stopped: None,
            shown_index: None,
            tags_asked: HashSet::new(),
            hovered_post: None,
            show_tags: false,
            show_controls: true,
            show_settings: false,
            onboarding,
            locked: false,
            tab: Tab::Appearance,
            show_pools: false,
            show_mosaic: false,
            reading_list: false,
            mosaic_seek: false,
            back: vec![],
            here: Screen::default(),
            replaced: None,
            notices: vec![],
            unfave: None,
            progress: String::new(),
            follow_box: String::new(),
            follow_unknown: vec![],
            follow_find: String::new(),
            removed: vec![],
            stats: None,
            notes: HashMap::new(),
            pool_counts: HashMap::new(),
            resume_pool: None,
            pool_counts_asked: false,
            recording: None,
            suggest: Suggest::default(),
            home_kept: None,
            wheel: 0.0,
            roll: Default::default(),
            swipe: Swipe::default(),
            spike: Spike::default(),
            player_rect: egui::Rect::NOTHING,
            drawer_open: false,
            drawer_forced: false,
            drawer_swiped: false,
            on_screen: OnScreen::default(),
            zoom: Zoom::new(String::new()),
            changed_at: None,
            window: match cc.window_handle().map(|h| h.as_raw()) {
                Ok(raw_window_handle::RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                _ => None,
            },
            title_theme: None,
            ratios: HashMap::new(),
            ambient: (String::new(), String::new(), Instant::now()),
            pool_filter: String::new(),
            video: None,
            video_speed: 1.0,
            hover_motion: None,
            preview_video: None,
            covers: HashMap::new(),
            covers_asked: Default::default(),
            first_cover: String::new(),
            video_error: None,
            make_player: None,
            unlock: None,
            audio_devices: None,
            audio_checked: None,
            sound_cut: false,
            alert: None,
            step: 1,
            spread: false,
            skipped: 0,
            hook: std::env::var_os("MSG_SHOT").map(|p| (p.into(), Instant::now(), false)),
            script: std::env::var("MSG_SCRIPT").ok().map(|text| {
                let steps = text.split(',').filter_map(|s| s.split_once(':')).filter_map(|(t, a)| Some((t.trim().parse().ok()?, a.trim().to_string()))).collect();
                (Instant::now(), steps)
            }),
        };
        // Kept, so the player can be made again once a fetched libmpv is here (Msg::VideoReady).
        let (get, ctx) = (cc.get_proc_address.clone(), cc.egui_ctx.clone());
        let make_player = move || Player::new(get.as_deref().ok_or_else(|| "no OpenGL".to_string())?, ctx.clone());
        match make_player() {
            Ok(player) => app.video = Some(player),
            Err(e) => app.video_error = Some(e),
        }
        if app.video_error.as_deref() == Some(super::video::MISSING) {
            super::update::install_mpv(&app.engine, app.tx.clone());
        }
        app.make_player = Some(Box::new(make_player));
        app.show_tags = app.flag("showTags");
        // The interface at the size it was left.
        cc.egui_ctx.set_zoom_factor(app.number("uiScale") as f32);
        super::theme::install(&cc.egui_ctx);
        theme::set_motion(&cc.egui_ctx, &app.text("animations"));
        app.apply_theme(&cc.egui_ctx);
        app.apply_favorite_order();
        app.rebuild_favorites();
        app.refresh_copies();
        app.locked = app.pin_set();
        // Beta (122): the screensaver only shows; MSG itself may be open, so none of the start's work is done.
        if saver {
            media::SAVER.store(true, std::sync::atomic::Ordering::Relaxed);
            media::clear_video_files();
            app.start_saver();
            app.here = app.screen();
            return app;
        }
        media::clear_video_files();
        if app.flag("betaGamepad") {
            super::gamepad::start(app.engine.wake.clone());
        }
        if app.flag("betaTray") {
            app.start_tray();
        }
        if app.flag("betaWallpaper") {
            media::rotate_wallpaper(app.engine.clone());
        }
        let (limit, max_age) = (media::disk_limit(&app.store), media::disk_max_age(&app.store));
        std::thread::spawn(move || media::trim_disk_cache(limit, max_age));
        app.downloader.schedule(Duration::from_secs(15));
        hydrus::expire(&app.engine);
        super::update::clean_up();
        // Not on the first start: the welcome page lets the user say no first (and the exe is new anyway).
        if app.flag("autoUpdate") && !app.store.first_run {
            super::update::install_latest(&app.engine, app.tx.clone());
        }
        let (engine, tx) = (app.engine.clone(), app.tx.clone());
        std::thread::spawn(move || {
            if let Err(e) = engine.store.backup_daily() {
                let _ = tx.send(Msg::Notice(format!("Today's backup failed: {e}")));
                engine.wake();
            }
        });
        if app.auto_follow_limit() > 0.0 {
            favorites::fetch_tag_groups(&app.engine, app.tx.clone(), &app.fav.items);
        }
        // Beta (31): so the Pools button can tell of new pages at once.
        if app.flag("betaPoolPages") {
            app.ask_pool_counts();
        }
        if let Ok(text) = std::env::var("MSG_SEARCH") {
            app.start_search(&text);
        } else if app.reading_home() {
            app.open_reading();
        } else if app.hot_home() {
            app.open_hot();
        }
        app.here = app.screen();
        app
    }

    /// Beta (122): the screensaver: the favorites in a random order (without any, the front page), playing, with
    /// nothing over them.
    fn start_saver(&mut self) {
        self.saver = Some((Instant::now(), None));
        // Beta (115): behind the PIN the screensaver shows nothing.
        if self.locked {
            return;
        }
        if self.fav.items.is_empty() {
            self.open_reading();
        } else {
            self.fav.random = true;
            self.open_favorites(true);
        }
        self.show_mosaic = false;
        self.playing = true;
    }

    /// Beta (122): the screensaver ends at the first key, click, wheel or move of the pointer, after a moment so
    /// that the start's own events don't end it.
    fn saver_input(&mut self, ctx: &egui::Context) {
        const CALM: Duration = Duration::from_millis(1500);
        let Some((started, at)) = self.saver.as_mut() else { return };
        ctx.set_cursor_icon(egui::CursorIcon::None);
        let (pos, pressed) = ctx.input(|i| {
            let pressed = i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::PointerButton { pressed: true, .. } | egui::Event::MouseWheel { .. }));
            (i.pointer.latest_pos(), pressed)
        });
        if started.elapsed() < CALM {
            *at = pos.or(*at);
            ctx.request_repaint_after(CALM - started.elapsed());
            return;
        }
        let moved = match (*at, pos) {
            (Some(a), Some(p)) => (a - p).length() > 12.0,
            (None, Some(p)) => {
                *at = Some(p);
                false
            }
            _ => false,
        };
        if pressed || moved {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Beta (130): the slideshow has a window of its own (on another screen when there is one), and this one keeps
    /// the pages: where it would show the slideshow, it shows the mosaic, which follows it.
    pub fn two_screens(&self) -> bool {
        self.flag("betaSecondScreen") && !self.second.closed && self.saver.is_none() && !self.locked && self.presenting.is_none() && !self.onboarding
    }

    /// With two screens (beta 130) this window has the mosaic in place of the slideshow.
    fn keep_mosaic(&mut self) {
        if self.two_screens() && !self.covered() && self.current_ref().is_some() {
            self.show_mosaic = true;
        }
    }

    /// Beta (130): the slideshow in a window of its own, on another screen in fullscreen when there is one. The
    /// slideshow's keys work in it too.
    fn second_screen(&mut self, ctx: &egui::Context) {
        const TITLE: &str = "MSG slideshow";
        if !self.two_screens() {
            // Opened again (after presenting, say), it goes onto the other screen again.
            self.second.placed = false;
            return;
        }
        // It opens without taking the keys from this window, though going fullscreen on the other screen takes them.
        let builder = egui::ViewportBuilder::default().with_title(TITLE).with_inner_size([960.0, 720.0]).with_min_inner_size([320.0, 240.0]).with_active(false);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(TITLE), builder, |ui, _| {
            let ctx = ui.ctx().clone();
            if ctx.input(|i| i.viewport().close_requested()) {
                self.second.closed = true;
            }
            // Once Windows has the window: onto another screen, in fullscreen there.
            if !self.second.placed {
                if let Some(window) = super::screens::find(TITLE) {
                    self.second.placed = true;
                    theme::paint_title_bar(window, tok(&ctx), ctx.theme() == egui::Theme::Dark);
                    if super::screens::to_another(window, self.window) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    }
                }
            }
            self.handle_keys(&ctx);
            let area = ctx.content_rect();
            self.ambient(ui, area);
            if self.current_ref().is_none() {
                ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, "The slideshow shows here.", egui::FontId::proportional(18.0), tok(&ctx).text2);
                return;
            }
            self.slideshow(ui);
        });
    }

    /// The slideshow: the picture, the player over it, the info line and the drawer.
    fn slideshow(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.show_tags {
            egui::Panel::right("pinned drawer").exact_size(DRAWER_SPACE).resizable(false).show_separator_line(false).frame(egui::Frame::NONE).show(ui, |_| {});
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.viewer(ui));
        self.player(&ctx);
        if self.flag("betaInfoLine") {
            self.info_line(&ctx);
        }
        self.drawer(&ctx);
    }

    /// Beta (131): when PuryFi is back to censor, what failed meanwhile is tried again; while it isn't there, a
    /// notice says why the pictures wait.
    fn watch_puryfi(&mut self) {
        use super::puryfi::Status;
        let now = super::puryfi::status();
        if !self.flag("betaPuryfi") || now == self.puryfi_seen {
            return;
        }
        match &now {
            Status::Ready(_) => self.media.forget_failed(),
            Status::Waiting => self.notice(format!("Pictures wait for PuryFi: in its options › Plugins, register a WebSocket plugin at ws://localhost:{}.", self.number("puryfiPort"))),
            Status::Asking(_) => self.notice("Pictures wait for PuryFi: let MSG process media in PuryFi's Plugins."),
            Status::Failed(e) => self.notice(format!("MSG can't listen for PuryFi ({e}).")),
            Status::Off => {}
        }
        self.puryfi_seen = now;
    }

    /// Beta (23): MSG's icon in the notification area and the reading list read in the background.
    pub fn start_tray(&self) {
        if let Some(window) = self.window {
            super::tray::start(window, self.engine.wake.clone());
        }
        super::tray::watch(self.engine.clone());
    }

    /// Beta (23): the reading list read now, its result as a notice (and a notification, whether MSG is in front or not).
    pub fn check_new_posts(&self) {
        let (engine, tx) = (self.engine.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let text = match super::tray::check(&engine, true) {
                Some((title, from)) => format!("{title} in the reading list, from {from}."),
                None => "Nothing new in the reading list since the last look.".into(),
            };
            let _ = tx.send(Msg::Notice(text));
            engine.wake();
        });
    }

    /// Beta (115): a PIN is asked when MSG starts.
    pub fn pin_set(&self) -> bool {
        self.flag("betaPinLock") && !self.text("pinLock").is_empty()
    }

    /// Beta (115): the PIN typed on the lock page; the right one opens MSG.
    pub fn try_pin(&mut self, pin: &str) -> bool {
        let right = super::secret::pin_matches(pin, &self.text("pinLock"));
        if right {
            self.locked = false;
        }
        right
    }

    /// Nothing over the picture, not even the pages when the list is empty: the screensaver and presenting.
    fn bare(&self) -> bool {
        self.saver.is_some() || self.presenting.is_some()
    }

    /// Beta (126): presenting: only what the sites rated safe, in fullscreen with nothing over it, and only the keys
    /// that go through the slides. A search's later pages are sifted too, and what was left out stays out after.
    fn present(&mut self, ctx: &egui::Context) {
        let key = self.current_ref().map(Slide::key);
        match self.presenting.take() {
            Some(was_full) => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(was_full)),
            None if !self.list().iter().any(|s| s.safe) => {
                self.notice("Nothing here is rated safe by its site, so presenting didn't start. Favorites saved before this version don't know their rating.");
                return;
            }
            None => {
                self.presenting = Some(ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                (self.show_settings, self.show_pools, self.show_mosaic, self.playing) = (false, false, false, true);
                if let Some(search) = self.search.as_mut().filter(|_| self.mode == Mode::Slideshow) {
                    search.slides.retain(|s| s.safe);
                }
            }
        }
        self.rebuild_favorites();
        let at = key.and_then(|k| self.list().iter().position(|s| s.key() == k)).unwrap_or(0);
        self.set_idx(at);
    }

    // ---------- settings ----------

    pub fn flag(&self, key: &str) -> bool {
        self.store.flag(key)
    }

    pub fn text(&self, key: &str) -> String {
        self.store.get(key).and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
    }

    pub fn number(&self, key: &str) -> f64 {
        self.store.number(key)
    }

    /// How many of the artists with the most favorites the reading list follows by itself (0 = none).
    pub fn auto_follow_limit(&self) -> f64 {
        self.number("autoFollowArtists")
    }

    /// The front page is the reading list's mosaic, unless the quick search cards were chosen.
    pub fn reading_home(&self) -> bool {
        !matches!(self.text("frontPage").as_str(), "search" | "hot")
    }

    /// The front page is the hottest posts of the chosen time (`hotPeriod`).
    pub fn hot_home(&self) -> bool {
        self.text("frontPage") == "hot"
    }

    /// The Hottest front page is the page on top.
    pub fn on_hot(&self) -> bool {
        self.on_mosaic() && self.mode == Mode::Slideshow && self.search.as_ref().is_some_and(|s| s.text.starts_with(HOT_QUERY))
    }

    /// Searches open as a mosaic, not straight as a slideshow.
    pub fn mosaic_first(&self) -> bool {
        self.flag("mosaicFirst")
    }

    /// A key (store::SECRETS) is sealed when `encryptKeys` is on.
    pub fn set(&self, key: &str, value: Value) {
        let value = match value {
            Value::String(s) if !s.is_empty() && super::store::SECRETS.contains(&key) && self.flag("encryptKeys") => Value::String(super::secret::seal(&s)),
            other => other,
        };
        self.store.data.lock().unwrap().insert(key.to_string(), value);
        self.store.save();
    }

    pub fn notice(&mut self, text: impl Into<String>) {
        let text = text.into();
        // The same line again (each followed search on a site that failed) shows once, from now.
        self.notices.retain(|(t, _)| *t != text);
        self.notices.push((text, Instant::now()));
        if self.notices.len() > 4 {
            self.notices.remove(0);
        }
    }

    pub fn apply_theme(&self, ctx: &egui::Context) {
        if let Some(name) = theme::renamed(&self.text("themeName")) {
            self.set("themeName", json!(name));
        }
        // The user's own accent colour on the theme, if one is chosen.
        let has_light = theme::set_theme(ctx, &self.text("themeName"), theme::hex_color(&self.text("accentColor")));
        ctx.set_theme(match self.text("appTheme").as_str() {
            _ if !has_light => egui::ThemePreference::Dark,
            "light" => egui::ThemePreference::Light,
            "system" => egui::ThemePreference::System,
            _ => egui::ThemePreference::Dark,
        });
    }

    pub fn refresh_copies(&mut self) {
        self.copies = if self.flag("useLocalCopies") { downloads::local_copies(&self.store) } else { HashMap::new() };
    }

    /// Settings that change what the background job or the lists depend on.
    /// Puts a backup in place of the settings and favorites. The keys and this computer's own settings (where the
    /// backups go, their encryption, the keys' sealing) stay; the settings before it go into a backup first.
    pub fn restore(&mut self, ctx: &egui::Context, mut data: serde_json::Map<String, Value>) -> Result<std::path::PathBuf, String> {
        let before = self.store.backup_before_restore()?;
        {
            let mut current = self.store.data.lock().unwrap();
            for key in super::store::SECRETS.iter().chain(&["backupFolder", "backupEncrypt", "encryptKeys"]) {
                match current.get(*key) {
                    Some(value) => data.insert(key.to_string(), value.clone()),
                    None => data.remove(*key),
                };
            }
            *current = data;
        }
        self.store.save();
        self.fav = Favorites::load(&self.store);
        self.hotkeys = Hotkeys::load(&self.store);
        self.show_tags = self.flag("showTags");
        theme::set_motion(ctx, &self.text("animations"));
        self.apply_theme(ctx);
        self.apply_favorite_order();
        self.refresh_copies();
        self.settings_changed();
        Ok(before)
    }

    pub fn settings_changed(&mut self) {
        self.downloader.schedule(Duration::from_secs(5));
        self.rebuild_favorites();
    }

    pub fn rebuild_favorites(&mut self) {
        let offline = self.flag("offlineMode");
        // Beta (82): only the collection's posts, when one is chosen; (86) only the deleted ones, when asked.
        let only: Option<HashSet<String>> = self.fav_collection.as_ref().and_then(|name| self.collections().into_iter().find(|c| &c.0 == name)).map(|c| c.1.into_iter().collect());
        let (deleted_only, presenting) = (self.fav_deleted_only, self.presenting.is_some());
        let copies = &self.copies;
        self.fav.rebuild(&|s| {
            (!offline || downloads::display_url(copies, &s.file_url) != s.file_url)
                && only.as_ref().is_none_or(|set| set.contains(&post_key(s)))
                && (!deleted_only || s.deleted)
                && (!presenting || s.safe)
        });
    }

    /// Beta (82): the collections, named lists of favorites: (name, its posts as site/id).
    pub fn collections(&self) -> Vec<(String, Vec<String>)> {
        let list = self.store.get("collections").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        list.iter().filter_map(|c| Some((c["name"].as_str()?.to_string(), c["posts"].as_array()?.iter().filter_map(|p| p.as_str().map(String::from)).collect()))).collect()
    }

    fn save_collections(&self, list: Vec<(String, Vec<String>)>) {
        self.set("collections", Value::Array(list.into_iter().map(|(name, posts)| json!({"name": name, "posts": posts})).collect()));
    }

    /// Beta (82): a new, empty collection (once by each name).
    pub fn new_collection(&mut self, name: &str) {
        let name = name.trim();
        let mut list = self.collections();
        if !name.is_empty() && !list.iter().any(|c| c.0 == name) {
            list.push((name.to_string(), vec![]));
            self.save_collections(list);
        }
    }

    /// Beta (82): the collection gone (its posts stay favorites).
    pub fn remove_collection(&mut self, name: &str) {
        let mut list = self.collections();
        list.retain(|c| c.0 != name);
        self.save_collections(list);
        if self.fav_collection.as_deref() == Some(name) {
            self.fav_collection = None;
            self.rebuild_favorites();
        }
    }

    /// Beta (82): the post into the collection, or out of it. One put in becomes a favorite too.
    pub fn toggle_in_collection(&mut self, name: &str, slide: &Slide) {
        let key = post_key(slide);
        let mut list = self.collections();
        let Some(collection) = list.iter_mut().find(|c| c.0 == name) else { return };
        let had = collection.1.contains(&key);
        if had {
            collection.1.retain(|k| *k != key);
        } else {
            collection.1.push(key);
        }
        self.save_collections(list);
        if !had && !self.fav.contains(slide) {
            self.toggle_favorite_of(slide.clone());
        }
        if self.mode == Mode::Favorites && self.fav_collection.as_deref() == Some(name) {
            self.rebuild_favorites();
            let i = self.idx();
            self.set_idx(i);
        }
    }

    // ---------- the list being shown ----------

    pub fn list(&self) -> &[Slide] {
        match self.mode {
            Mode::Slideshow => self.search.as_ref().map(|s| s.slides.as_slice()).unwrap_or(&[]),
            Mode::Favorites => &self.fav.view,
        }
    }

    pub fn idx(&self) -> usize {
        self.cur[self.mode as usize]
    }

    pub fn set_idx(&mut self, i: usize) {
        let len = self.list().len();
        self.cur[self.mode as usize] = if len == 0 { 0 } else { i.min(len - 1) };
        self.shown_at = None;
        // The new slide's clock starts in the next frame. A frame that came from a timer is followed by no other by itself.
        self.engine.wake();
    }

    /// e621's tag categories for the slide on the screen and the mosaic tile under the pointer, once each.
    fn ask_tag_groups(&mut self) {
        let shown = if self.out_of_sight() { None } else { self.current_ref() };
        let wanted: Vec<Slide> = shown
            .into_iter()
            .chain(self.hovered_post.as_ref())
            .filter(|s| favorites::lacks_tag_groups(s) && !self.tags_asked.contains(&super::slide::id_text(&s.id)))
            .cloned()
            .collect();
        if !wanted.is_empty() {
            self.tags_asked.extend(wanted.iter().map(|s| super::slide::id_text(&s.id)));
            favorites::fetch_tag_groups(&self.engine, self.tx.clone(), &wanted);
        }
    }

    pub fn current(&self) -> Option<Slide> {
        self.current_ref().cloned()
    }

    /// The slide on the screen, borrowed (for what is asked on every frame).
    pub fn current_ref(&self) -> Option<&Slide> {
        self.list().get(self.idx())
    }

    /// A page is over the slideshow in this window.
    pub fn covered(&self) -> bool {
        self.show_pools || self.show_settings || self.show_mosaic
    }

    /// The slideshow is nowhere to be seen (a page is over it, and it has no window of its own: beta 130): no clock,
    /// no video, no downloads for it, and no keys that act on its slide.
    pub fn out_of_sight(&self) -> bool {
        self.covered() && !self.two_screens()
    }

    /// The picture on the screen is zoomed in: the wheel and two fingers move it instead of the slides.
    fn zoomed(&self) -> bool {
        self.zoom.z > 1.0 && !self.out_of_sight() && self.current_ref().is_some_and(|s| self.shown_url(s) == self.zoom.url)
    }

    /// The mosaic is the page on top.
    pub fn on_mosaic(&self) -> bool {
        self.show_mosaic && !self.show_pools && !self.show_settings
    }

    /// The reading list's mosaic is the page on top.
    pub fn on_reading(&self) -> bool {
        self.on_mosaic() && self.reading_list && self.mode == Mode::Slideshow
    }

    /// The front page is showing, in either of its forms.
    pub fn on_home(&self) -> bool {
        self.on_reading() || self.on_hot() || (!self.covered() && self.mode == Mode::Slideshow && self.search.is_none())
    }

    /// From the mosaic to the slideshow, running from the first post.
    pub fn start_slideshow(&mut self) {
        self.show_mosaic = false;
        self.set_idx(0);
        self.playing = true;
    }

    pub fn move_by(&mut self, delta: i64) {
        let len = self.list().len() as i64;
        if len == 0 {
            return;
        }
        if delta != 0 {
            self.step = delta.signum();
        }
        // Beta (41): a page at a time would show the right-hand page again on the left.
        let delta = if self.spread && !self.out_of_sight() && delta.abs() == 1 { delta * 2 } else { delta };
        let i = self.idx() as i64 + delta;
        // Past the end: on to the start (favorites), or stay while more is loading.
        let i = if i >= len {
            if self.mode == Mode::Favorites || !self.search.as_ref().is_some_and(|s| s.has_more()) { 0 } else { len - 1 }
        } else {
            i.max(0)
        };
        self.set_idx(i as usize);
    }

    // ---------- going back ----------

    fn screen(&self) -> Screen {
        Screen {
            mode: self.mode,
            settings: self.show_settings,
            pools: self.show_pools,
            mosaic: self.show_mosaic,
            reading_list: self.reading_list,
            search: self.search.as_ref().map(|s| s.text.clone()),
        }
    }

    /// The search is about to be replaced: Esc can bring it back.
    fn set_aside_search(&mut self) {
        if self.reading_list {
            if let Some(search) = self.search.as_ref().filter(|s| !s.loading) {
                self.home_kept = Some((search.clone(), self.cur[Mode::Slideshow as usize], Instant::now()));
            }
        }
        self.replaced = self.search.take().map(|s| (s, self.cur[Mode::Slideshow as usize]));
    }

    /// Returns to the screen before, and its search where it was left. False if there is none.
    pub fn go_back(&mut self) -> bool {
        let Some((screen, left)) = self.back.pop() else { return false };
        match left {
            Some((search, i)) => {
                self.query = search.text.clone();
                self.search = Some(search);
                self.cur[Mode::Slideshow as usize] = i;
            }
            None if screen.search.is_none() => self.search = None,
            None => {}
        }
        self.mode = screen.mode;
        self.show_settings = screen.settings;
        self.show_pools = screen.pools;
        self.mosaic_seek = screen.mosaic && !self.show_mosaic;
        self.show_mosaic = screen.mosaic;
        self.reading_list = screen.reading_list;
        self.shown_at = None;
        self.here = screen;
        true
    }

    // ---------- searching ----------

    pub fn start_search(&mut self, text: &str) {
        self.start_search_on(text, None);
    }

    /// Beta (29): the artist's page: their posts on the site of the post they were found on, newest first, under a
    /// head with their name, newest or best, Follow and their own pages (settings_ui::artist_head).
    pub fn open_artist(&mut self, name: &str, site: Site) {
        if self.artist.as_ref().is_none_or(|a| a.name != name || a.site != site) {
            self.artist = Some(ArtistPage { site, name: name.into(), links: vec![] });
            session::artist_links(&self.engine, self.tx.clone(), site, name.into());
        }
        self.start_search_on(name, Some(site));
        // The head is on the mosaic.
        self.show_mosaic = true;
    }

    /// Beta (29): the artist page, when the search on the screen is one.
    pub fn artist_page(&self) -> Option<&ArtistPage> {
        let search = self.search.as_ref().filter(|_| self.mode == Mode::Slideshow && !self.reading_list && self.flag("betaArtistPage"))?;
        self.artist.as_ref().filter(|a| search.only == Some(a.site) && (search.text == a.name || search.text == best_of(&a.name)))
    }

    /// With `only` the search reads that site, whatever is ticked, and stays out of the history (a post's family).
    pub fn start_search_on(&mut self, text: &str, only: Option<Site>) {
        self.mode = Mode::Slideshow;
        self.show_pools = false;
        self.show_settings = false;
        self.show_mosaic = self.mosaic_first();
        self.generation += 1;
        self.close_search_list();
        let text = text.trim();
        self.query = text.to_string();
        let sites = only.map_or_else(|| session::ticked_sites(&self.store), |site| vec![site]);
        if sites.is_empty() {
            self.notice("Tick at least one site (Sites ▾).");
            return;
        }
        self.set_aside_search();
        let mut search = Search::new(self.generation, text, sites, &self.store);
        search.only = only;
        self.search = Some(search);
        self.reading_list = false;
        self.cur[Mode::Slideshow as usize] = 0;
        self.shown_at = None;
        // Beta (116): a private session remembers no searches.
        if self.flag("storeHistory") && !self.flag("betaPrivate") && !text.is_empty() && only.is_none() {
            let mut history: Vec<Value> = self.store.get("searchHistory").and_then(|v| v.as_array().cloned()).unwrap_or_default();
            history.retain(|h| h.as_str() != Some(text));
            history.push(json!(text));
            let extra = history.len().saturating_sub(100);
            history.drain(..extra);
            self.set("searchHistory", Value::Array(history));
        }
        self.load_more();
    }

    /// The Hottest front page: the best scored posts of the chosen time on the ticked sites that can search by age.
    /// Not saved in the history.
    pub fn open_hot(&mut self) {
        let (text, sites) = self.hot_search();
        self.mode = Mode::Slideshow;
        self.show_pools = false;
        self.show_settings = false;
        self.show_mosaic = true;
        if self.search.as_ref().is_some_and(|s| s.text == text) && self.search_current() {
            return;
        }
        if sites.is_empty() {
            self.notice("Hottest needs e621, Danbooru, Konachan, Yande.re, Derpibooru or Tantabus ticked (Sites ▾).");
            return;
        }
        self.generation += 1;
        self.close_search_list();
        self.query.clear();
        self.set_aside_search();
        self.search = Some(self.hot_now());
        self.reading_list = false;
        self.cur[Mode::Slideshow as usize] = 0;
        self.shown_at = None;
        self.load_more();
    }

    fn hot_period(&self) -> &'static str {
        ["day", "month", "year"].into_iter().find(|p| *p == self.text("hotPeriod")).unwrap_or("week")
    }

    /// Beta (26): how many periods back Hottest is.
    fn hot_back(&self) -> i64 {
        if self.flag("betaHotDays") { self.hot_back } else { 0 }
    }

    /// Hottest's search words (with the chosen period) and the ticked sites that can search by age.
    fn hot_search(&self) -> (String, Vec<Site>) {
        let back = match self.hot_back() {
            0 => String::new(),
            n => format!("-{n}"),
        };
        (format!("{HOT_QUERY}{}{back}", self.hot_period()), session::ticked_sites(&self.store).into_iter().filter(|s| sites::hot_supported(*s)).collect())
    }

    /// Hottest as it starts now: from Hydrus first, except an earlier period (beta), which isn't kept there.
    fn hot_now(&self) -> Search {
        let (text, sites) = self.hot_search();
        let search = Search::new(self.generation, &text, sites, &self.store);
        if self.hot_back() > 0 { search } else { hydrus::front_page(&self.store, search, &text.replace(HOT_QUERY, "msg:hot:")) }
    }

    /// Beta (26): ◀ and ▶ by the Hottest switch, a period at a time, and which one it is. Right to left.
    fn hot_steps(&mut self, ui: &mut egui::Ui) {
        let later = ui.add_enabled_ui(self.hot_back > 0, |ui| theme::icon_button(ui, icon::FORWARD, "Later", false)).inner.clicked();
        let period = self.hot_period();
        let label = if self.hot_back == 0 {
            format!("Last {period}")
        } else {
            let today = chrono::Local::now().date_naive();
            let (first, last) = sites::hot_span(today, period, self.hot_back);
            let short = |d: chrono::NaiveDate| d.format(if chrono::Datelike::year(&d) == chrono::Datelike::year(&today) { "%-d %b" } else { "%-d %b %Y" }).to_string();
            if first == last { last.format("%a %-d %b").to_string() } else { format!("{} – {}", short(first), short(last)) }
        };
        ui.label(RichText::new(label).font(theme::medium(12.5)));
        let earlier = theme::icon_button(ui, icon::BACK, "Earlier", false).clicked();
        if later || earlier {
            self.hot_back += if earlier { 1 } else { -1 };
            self.open_hot();
        }
    }

    /// The search as it would start now, with the settings as they are now (nothing is read yet).
    fn search_now(&self, search: &Search) -> Search {
        if self.reading_list {
            hydrus::front_page(&self.store, Search::many(self.generation, &session::reading_list(&self.store), &self.store), "msg:home")
        } else if search.text.starts_with(HOT_QUERY) {
            self.hot_now()
        } else if let Some(site) = search.only {
            let mut new = Search::new(self.generation, &search.text, vec![site], &self.store);
            new.only = Some(site);
            new
        } else {
            Search::new(self.generation, &search.text, session::ticked_sites(&self.store), &self.store)
        }
    }

    /// No setting the search reads has changed since it started: what it has loaded can be shown as it is.
    fn search_current(&self) -> bool {
        // The history is a list of its own, not read again (beta 56).
        self.search.as_ref().is_some_and(|s| s.text == HISTORY || s.same_as(&self.search_now(s)))
    }

    /// Beta (56): the posts looked at last, newest first, as a list of its own.
    pub fn open_history(&mut self) {
        self.mode = Mode::Slideshow;
        self.show_pools = false;
        self.show_settings = false;
        self.show_mosaic = true;
        self.generation += 1;
        self.close_search_list();
        self.query.clear();
        self.set_aside_search();
        let mut search = Search::new(self.generation, HISTORY, vec![], &self.store);
        search.slides = self.viewed.history();
        self.search = Some(search);
        self.reading_list = false;
        self.cur[Mode::Slideshow as usize] = 0;
        self.shown_at = None;
    }

    /// Beta (56): the history is the page on top.
    pub fn on_history(&self) -> bool {
        self.on_mosaic() && self.mode == Mode::Slideshow && self.search.as_ref().is_some_and(|s| s.text == HISTORY)
    }

    /// After the settings page: the search starts again only if a setting it reads was changed there.
    fn renew_search(&mut self) {
        let Some(old) = self.search.as_ref().filter(|_| !self.search_current()) else { return };
        let mut new = self.search_now(old);
        self.generation += 1;
        new.generation = self.generation;
        self.search = Some(new);
        self.home_kept = None;
        self.cur[Mode::Slideshow as usize] = 0;
        self.shown_at = None;
        self.load_more();
    }

    /// The reading list page; its search starts unless it is the one already loaded.
    pub fn open_reading(&mut self) {
        self.mode = Mode::Slideshow;
        self.show_pools = false;
        self.show_settings = false;
        self.show_mosaic = true;
        if self.refresh_auto_follow() {
            self.home_kept = None;
            self.start_reading();
        } else if !self.reading_list {
            self.start_reading();
        }
    }

    /// The followed searches together, newest first (not saved in the history).
    pub fn start_reading(&mut self) {
        // Coming back from elsewhere soon: as it was left. Asked for on the list itself: read again.
        let now = hydrus::front_page(&self.store, Search::many(self.generation, &session::reading_list(&self.store), &self.store), "msg:home");
        let kept = if self.reading_list { None } else { self.home_kept.take().filter(|k| k.2.elapsed() < HOME_KEEP && k.0.same_as(&now)) };
        self.generation += 1;
        self.query.clear();
        self.set_aside_search();
        self.home_kept = None;
        self.reading_list = true;
        self.shown_at = None;
        if let Some((search, slide, _)) = kept {
            self.search = Some(search);
            self.cur[Mode::Slideshow as usize] = slide;
            return;
        }
        let mut now = now;
        now.generation = self.generation;
        if self.flag("betaThrowback") {
            now.pin(favorites::throwback(&self.fav.items, chrono::Local::now().date_naive()));
        }
        self.search = Some(now);
        self.cur[Mode::Slideshow as usize] = 0;
        self.load_more();
    }

    /// The artists with the most favorites join the reading list and those no longer among them leave; what is
    /// followed by hand or was unfollowed is left alone. Returns whether the list changed.
    fn refresh_auto_follow(&mut self) -> bool {
        let list: Vec<Value> = self.store.get("readingList").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let (old, mut kept): (Vec<Value>, Vec<Value>) = list.into_iter().partition(|e| e["auto"] == true);
        let ignored = self.store.get("readingListIgnored").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let skip: HashSet<String> = ignored.iter().chain(kept.iter().map(|e| &e["tags"])).filter_map(|t| t.as_str().map(String::from)).collect();
        // A paused one stays paused (beta 20).
        let paused: HashSet<&str> = old.iter().filter(|e| e["paused"] == true).filter_map(|e| e["tags"].as_str()).collect();
        let new: Vec<Value> = favorites::top_artists(&self.fav.items, &skip, self.auto_follow_limit() as usize)
            .into_iter()
            .map(|(tags, sites)| match paused.contains(tags.as_str()) {
                true => json!({"tags": tags, "sites": sites, "auto": true, "paused": true}),
                false => json!({"tags": tags, "sites": sites, "auto": true}),
            })
            .collect();
        if new == old {
            return false;
        }
        kept.extend(new);
        self.set("readingList", Value::Array(kept));
        true
    }

    /// Follows the search (on the ticked sites, or `only` that one), or stops following it; what is unfollowed isn't
    /// followed automatically again.
    pub fn toggle_follow(&mut self, tags: &str, only: Option<Site>) {
        self.home_kept = None;
        let mut list: Vec<Value> = self.store.get("readingList").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let mut ignored: Vec<Value> = self.store.get("readingListIgnored").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let before = list.len();
        list.retain(|e| e["tags"].as_str() != Some(tags));
        ignored.retain(|t| t.as_str() != Some(tags));
        let follow = list.len() == before;
        let sites = only.map_or_else(|| session::ticked_sites(&self.store), |s| vec![s]);
        if follow {
            list.push(json!({"tags": tags, "sites": sites.iter().map(|s| s.id()).collect::<Vec<_>>()}));
        } else {
            ignored.push(json!(tags));
        }
        // Beta (16): a one-tag search on e621 is (un)subscribed there too.
        let one_tag = !tags.is_empty() && !tags.contains(char::is_whitespace) && !tags.contains(':') && !tags.starts_with(['-', '~']);
        if one_tag && sites.contains(&Site::E621) && self.flag("betaE621Follows") && self.flag("e621SubscribeOnFollow") {
            session::e621_subscribe(&self.engine, self.tx.clone(), tags.to_string(), follow);
        }
        self.set("readingList", Value::Array(list));
        self.set("readingListIgnored", Value::Array(ignored));
    }

    /// Beta (20): the followed search stays on the list but isn't read, or is read again.
    pub fn toggle_pause(&mut self, tags: &str) {
        self.home_kept = None;
        let mut list: Vec<Value> = self.store.get("readingList").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        if let Some(entry) = list.iter_mut().filter_map(Value::as_object_mut).find(|e| e.get("tags").and_then(Value::as_str) == Some(tags)) {
            if entry.remove("paused").is_none() {
                entry.insert("paused".into(), json!(true));
            }
        }
        self.set("readingList", Value::Array(list));
    }

    /// Follows these searches (on the ticked sites), those not followed yet. Returns how many.
    pub fn follow_all(&mut self, names: &[String], only: Option<Site>) -> usize {
        self.home_kept = None;
        let mut list: Vec<Value> = self.store.get("readingList").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let mut ignored: Vec<Value> = self.store.get("readingListIgnored").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let sites: Vec<&str> = only.map_or_else(|| session::ticked_sites(&self.store), |s| vec![s]).iter().map(|s| s.id()).collect();
        let before = list.len();
        for name in names {
            if !list.iter().any(|e| e["tags"].as_str() == Some(name)) {
                list.push(json!({"tags": name, "sites": sites}));
            }
            ignored.retain(|t| t.as_str() != Some(name));
        }
        let added = list.len() - before;
        self.set("readingList", Value::Array(list));
        self.set("readingListIgnored", Value::Array(ignored));
        added
    }

    pub fn load_more(&mut self) {
        if let Some(search) = &mut self.search {
            search.load_more(&self.engine, self.tx.clone());
        }
    }

    fn handle_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::VideoReady => match self.make_player.as_ref().map(|make| make()) {
                    Some(Ok(player)) => {
                        (self.video, self.video_error) = (Some(player), None);
                        self.notice("Videos play now: libmpv was fetched.");
                    }
                    Some(Err(e)) => self.video_error = Some(e),
                    None => {}
                },
                Msg::Suggestions { token, tags } => {
                    if token == self.suggest.token {
                        self.suggest.tags = tags;
                        self.suggest.picked = None;
                    }
                }
                Msg::Batch(mut batch) => {
                    // Beta (55): what has been looked at already stays out, if so chosen.
                    if self.flag("betaSeen") && self.flag("hideSeen") {
                        batch.slides.retain(|s| !self.viewed.has_seen(&post_key(s)));
                    }
                    // Beta (126).
                    if self.presenting.is_some() {
                        batch.slides.retain(|s| s.safe);
                    }
                    // A search left while it was loading takes its answer all the same, for Esc. (The one on the screen
                    // comes first: Home can bring back a copy of one that is also waiting for Esc.)
                    let on_screen = self.search.as_ref().is_some_and(|s| s.generation == batch.generation);
                    if let Some(left) = self.back.iter_mut().filter_map(|(_, left)| left.as_mut()).find(|left| !on_screen && left.0.generation == batch.generation) {
                        left.0.accept(batch);
                        continue;
                    }
                    let Some(search) = self.search.as_mut().filter(|s| s.generation == batch.generation) else { continue };
                    let warnings = batch.warnings.clone();
                    let added = search.accept(batch);
                    if let Some(tag) = &search.home {
                        hydrus::remember(&self.engine, tag, search.slides[search.slides.len() - added..].to_vec());
                    }
                    let gave_up = search.dry >= session::DRY_PAGES;
                    // A page that brought nothing (a front page's Hydrus part failed or was all seen) goes on at once:
                    // otherwise only scrolling the mosaic asks for more, and an empty mosaic said "No posts".
                    if added == 0 && !gave_up {
                        search.load_more(&self.engine, self.tx.clone());
                    }
                    let empty = (search.slides.is_empty() && !search.loading && (gave_up || !search.has_more())).then(|| sites::hidden_reason(search.hidden()));
                    for w in warnings {
                        self.notice(w);
                    }
                    match empty.as_deref() {
                        Some("") => self.notice("No results."),
                        Some(why) => self.notice(format!("No results: {why}. Filtering is in Settings.")),
                        None => {}
                    }
                }
                Msg::Notice(text) => self.notice(text),
                Msg::Search { text, site } => self.start_search_on(&text, Some(site)),
                Msg::PoolCounts(counts) => self.pool_counts.extend(counts),
                Msg::Notes { key, notes } => {
                    self.notes.insert(key, notes);
                }
                Msg::ArtistLinks { name, links } => {
                    if let Some(artist) = self.artist.as_mut().filter(|a| a.name == name) {
                        artist.links = links;
                    }
                }
                Msg::Sets(sets) => self.e621_sets = Some(sets),
                Msg::Browsed(query, cards) => self.browsed = (query, cards),
                Msg::E621Follows { names, error } => {
                    let added = self.follow_all(&names, Some(Site::E621));
                    self.notice(match error {
                        Some(e) if names.is_empty() => format!("Couldn't read what you follow on e621: {e}."),
                        Some(e) => format!("Following {added} more from e621 ({} there); part couldn't be read: {e}.", names.len()),
                        None => format!("Following {added} more from e621 ({} there).", names.len()),
                    });
                }
                Msg::MySets(sets) => self.my_sets = Some(sets),
                Msg::PostSets { post, sets } => {
                    self.post_sets.insert(post, sets);
                }
                Msg::Deleted { checked, deleted } => {
                    let count = self.fav.set_deleted(&checked, &deleted);
                    self.fav.save(&self.store);
                    self.notice(format!("{count} of your e621 favorites are deleted on e621."));
                }
                Msg::Follow { names, unknown, error } => {
                    let added = self.follow_all(&names, None);
                    self.notice(match &error {
                        Some(e) => format!("Couldn't check the names on e621 ({e}). They are in the box; Follow again follows them anyway."),
                        None if unknown.is_empty() => format!("Following {added} more."),
                        None => format!("Following {added} more. e621 doesn't know {} (left in the box; Follow again follows them anyway).", unknown.join(", ")),
                    });
                    if error.is_none() {
                        self.follow_box = unknown.join("\n");
                    }
                    self.follow_unknown = unknown;
                }
                Msg::Cover { key, slide } => {
                    self.covers.insert(key, *slide);
                }
                Msg::Progress(text) => self.progress = text,
                Msg::Imported { site, slides } => {
                    let found = slides.len();
                    let added = self.fav.add_many(slides);
                    self.fav.save(&self.store);
                    self.rebuild_favorites();
                    self.notice(format!("{site}: found {found} favorites, {added} new."));
                    self.settings_changed();
                }
                Msg::Downloaded(status) => {
                    self.refresh_copies();
                    self.notice(status);
                }
                Msg::TagGroups(found) => {
                    if let Some(search) = self.search.as_mut() {
                        favorites::set_tag_groups(&mut search.slides, &found);
                    }
                    if self.fav.set_tag_groups(&found) {
                        self.fav.save(&self.store);
                        if self.reading_list && self.refresh_auto_follow() {
                            self.start_reading();
                        }
                    }
                }
                Msg::Pools(found) => {
                    let mut pools: Vec<Value> = self.store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
                    for pool in found {
                        if !pools.iter().any(|p| p["id"] == pool["id"]) {
                            pools.push(pool);
                        }
                    }
                    self.set("savedPools", Value::Array(pools));
                    self.settings_changed();
                }
            }
        }
    }

    // ---------- actions ----------

    pub fn toggle_favorite(&mut self) {
        if let Some(slide) = self.current() {
            self.toggle_favorite_of(slide);
        }
    }

    pub fn toggle_favorite_of(&mut self, slide: Slide) {
        // Browsing the favorites, a removal takes a second press: the post leaves the list, and there is no undoing it.
        if self.mode == Mode::Favorites && self.fav.contains(&slide) && !self.unfave_armed(&slide) {
            self.unfave = Some((slide.file_url.clone(), Instant::now()));
            return self.notice("Press ♥ again to remove it from the favorites.");
        }
        self.unfave = None;
        let faved = self.fav.toggle(&slide);
        self.fav.save(&self.store);
        favorites::sync_e621(&self.engine, &self.tx, &slide, faved);
        super::hydrus::sync(&self.engine, &self.tx, &slide, faved);
        // Beta (82): no longer a favorite, in no collection either.
        let key = post_key(&slide);
        let mut list = self.collections();
        if !faved && list.iter().any(|c| c.1.contains(&key)) {
            list.iter_mut().for_each(|c| c.1.retain(|k| *k != key));
            self.save_collections(list);
        }
        if self.mode == Mode::Favorites {
            // The list shrank: stay at the same place.
            let i = self.idx();
            self.set_idx(i);
        }
        self.downloader.schedule(Duration::from_secs(5));
    }

    /// Beta (85): browsing the favorites, the one on the screen out at once, without the second press; undoUnfave
    /// (Ctrl+Z) puts it back where it was.
    fn unfave_now(&mut self) {
        if self.mode != Mode::Favorites {
            return self.notice("This removes favorites while you go through your favorites.");
        }
        let Some(slide) = self.current() else { return };
        let at = (self.fav.items.iter().position(|s| s.key() == slide.key()).unwrap_or(0), self.idx());
        self.unfave = Some((slide.file_url.clone(), Instant::now()));
        self.toggle_favorite_of(slide.clone());
        self.removed.push((slide, at));
        let undo = self.hotkeys.map.get("undoUnfave").and_then(|c| c.first()).map(|c| hotkeys::label(*c));
        self.notice(match undo {
            Some(key) => format!("Removed from the favorites ({key} puts it back)."),
            None => "Removed from the favorites.".into(),
        });
    }

    /// Beta (85): the last favorite removed with unfave back where it was.
    fn undo_unfave(&mut self) {
        let Some((slide, at)) = self.removed.pop() else { return self.notice("Nothing to put back.") };
        self.fav.put_back(slide.clone(), at);
        self.fav.save(&self.store);
        favorites::sync_e621(&self.engine, &self.tx, &slide, true);
        super::hydrus::sync(&self.engine, &self.tx, &slide, true);
        if self.mode == Mode::Favorites {
            self.set_idx(at.1);
        }
        self.notice("Put back in the favorites.");
    }

    /// ♥ was pressed once on this favorite, a moment ago.
    fn unfave_armed(&self, slide: &Slide) -> bool {
        self.unfave.as_ref().is_some_and(|(url, at)| *url == slide.file_url && at.elapsed() < UNFAVE_WAIT)
    }

    fn open_source(&self) {
        if let Some(slide) = self.current() {
            if let Some(url) = super::net::web_url(&slide.viewable_website_post_url) {
                let _ = open::that(super::net::rewrite(&self.store, url).as_str());
            }
        }
    }

    fn download_current(&mut self) {
        if let Some(slide) = self.current() {
            if slide.site_id == "LOCL" {
                return self.notice("That file is already on your computer.");
            }
            let name = downloads::download_name(&self.store, &slide, self.pool_name().as_deref());
            self.downloader.download_one(&slide.file_url, &slide.tags, &name);
            // Beta (88): what is worth keeping is a favorite too.
            if self.flag("betaDownloadFaves") && !self.fav.contains(&slide) {
                self.toggle_favorite_of(slide);
            }
        }
    }

    /// Beta (90): the e621 pool being read, if it is one.
    fn pool_being_read(&self) -> Option<u64> {
        self.search.as_ref().filter(|_| self.mode == Mode::Slideshow).and_then(|s| s.pool()).map(|p| p.0)
    }

    /// Beta (93): the page on the screen is the saved pool's place (`read`: the post, `readPage`: its page).
    fn note_pool_place(&mut self, slide: &Slide) {
        if !self.flag("betaPoolPlace") || self.resume_pool.is_some() {
            return;
        }
        let Some(id) = self.pool_being_read() else { return };
        let Some(page) = self.search.as_ref().and_then(|s| s.pool_page(slide)) else { return };
        let mut all: Vec<Value> = self.store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let Some(pool) = all.iter_mut().find(|p| p["id"].as_u64() == Some(id)) else { return };
        if pool["read"] == slide.id {
            return;
        }
        pool["read"] = slide.id.clone();
        pool["readPage"] = json!(page);
        self.set("savedPools", Value::Array(all));
    }

    /// Beta (93): a pool opened at its place shows that page (paused) once it is in the list, reading on until it is.
    fn resume_pool(&mut self) {
        let Some((id, post)) = self.resume_pool.clone() else { return };
        let Some(search) = self.search.as_ref().filter(|s| self.mode == Mode::Slideshow && s.pool().is_some_and(|p| p.0 == id)) else {
            // Another search came first.
            if self.search.as_ref().is_none_or(|s| !s.loading) {
                self.resume_pool = None;
            }
            return;
        };
        if let Some(n) = search.slides.iter().position(|s| s.id == post) {
            self.resume_pool = None;
            if !self.two_screens() {
                self.show_mosaic = false;
                self.playing = false;
            }
            self.set_idx(n);
        } else if !search.loading {
            if search.has_more() {
                self.load_more();
            } else {
                // Hidden by the filters now, or gone from the pool: the pool opens as it would.
                self.resume_pool = None;
            }
        }
    }

    fn save_pool_cbz(&mut self, id: u64) {
        self.downloader.pool_cbz(id);
        self.notice("Saving the pool as CBZ…");
    }

    /// The name of the pool being read, if it is one (a download's {pool}, beta).
    fn pool_name(&self) -> Option<String> {
        self.search.as_ref().filter(|_| self.mode == Mode::Slideshow).and_then(|s| s.pool()).map(|p| p.1.replace('_', " "))
    }

    fn copies_or(&self, url: &str) -> String {
        downloads::display_url(&self.copies, url)
    }

    /// The file a post is shown from: its offline copy first, then with the data saver (beta 47 + 48) the site's
    /// sample of a picture or e621's 480p or 720p video, and the original otherwise. A gif's sample is a still, so a
    /// gif stays whole. Downloads, copying and the wallpaper keep the original.
    pub fn shown_url(&self, slide: &Slide) -> String {
        let own = self.copies_or(&slide.file_url);
        if own != slide.file_url || !self.flag("betaDataSaver") {
            return own;
        }
        let [p480, p720] = &slide.video_samples;
        let small = match slide.media_type {
            MediaType::Image => slide.sample_file_url.as_ref(),
            MediaType::Video if self.text("dataSaverVideo") == "480p" => p480.as_ref().or(p720.as_ref()),
            MediaType::Video => p720.as_ref().or(p480.as_ref()),
            _ => None,
        };
        small.filter(|u| !u.is_empty()).cloned().unwrap_or(own)
    }

    /// Beta (35): the rest of the list in a random order (on the mosaic all of it). A search's later pages come
    /// shuffled too.
    fn shuffle(&mut self) {
        use rand::seq::SliceRandom;
        let from = if self.on_mosaic() { 0 } else { self.idx() + 1 };
        let list = match self.mode {
            Mode::Slideshow => match self.search.as_mut() {
                Some(search) => {
                    search.shuffled += 1;
                    &mut search.slides
                }
                None => return,
            },
            Mode::Favorites => {
                self.fav_view += 1;
                &mut self.fav.view
            }
        };
        if from < list.len() {
            list[from..].shuffle(&mut rand::thread_rng());
        }
        if from == 0 {
            self.set_idx(0);
            self.mosaic_seek = true;
        }
        self.notice("Shuffled.");
    }

    /// M: the sound off, or on again as the speaker button does (which also takes away the warning of a changed sound
    /// output).
    fn toggle_mute(&mut self) {
        let muted = !self.flag("videoMuted");
        self.set("videoMuted", json!(muted));
        if let Some(player) = &self.video {
            player.set_volume(self.number("videoVolume"), muted);
        }
        if !muted {
            (self.sound_cut, self.alert) = (false, None);
        }
        self.notices.retain(|(t, _)| t != "Sound off." && t != "Sound on.");
        self.notice(if muted { "Sound off." } else { "Sound on." });
    }

    /// The panic key (F12): the window out of sight at once, the slideshow stopped and the sound off (the speaker
    /// button turns it on again). It works on every page.
    fn panic(&mut self, ctx: &egui::Context) {
        self.playing = false;
        self.set("videoMuted", json!(true));
        if let Some(player) = &self.video {
            player.set_paused(true);
            player.set_volume(self.number("videoVolume"), true);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }

    /// Beta (36): + and − step through the usual tempos, and the new one is shown for a moment.
    fn change_tempo(&mut self, slower: bool) {
        const STEPS: [f64; 19] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 25.0, 30.0, 45.0, 60.0, 90.0, 120.0, 300.0, 600.0];
        let now = self.number("secondsPerSlide");
        let next = if slower { STEPS.iter().find(|s| **s > now) } else { STEPS.iter().rev().find(|s| **s < now) };
        let secs = next.copied().unwrap_or(now);
        self.set("secondsPerSlide", json!(secs));
        self.notices.retain(|(t, _)| !t.ends_with(" s a slide"));
        self.notice(format!("{secs} s a slide"));
    }

    /// The slideshow's own video, playing or paused (not a mosaic preview, not a picture).
    fn slide_video(&self) -> Option<&Player> {
        self.video.as_ref().filter(|p| !p.url.is_empty() && !p.url.starts_with(PREVIEW))
    }

    /// Beta (46): the video on the screen some seconds forward or back.
    fn seek_video(&mut self, seconds: f64) {
        if let Some(player) = self.slide_video() {
            player.seek_by(seconds);
        }
    }

    /// Beta (46): the next speed up or down, for this video and the ones after it until MSG closes.
    fn change_video_speed(&mut self, faster: bool) {
        const STEPS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
        let now = self.video_speed;
        let next = if faster { STEPS.iter().find(|s| **s > now) } else { STEPS.iter().rev().find(|s| **s < now) };
        self.video_speed = next.copied().unwrap_or(now);
        if let Some(player) = self.slide_video() {
            player.set_speed(self.video_speed);
        }
        self.notices.retain(|(t, _)| !t.ends_with("× speed"));
        self.notice(format!("{}× speed", self.video_speed));
    }

    /// Beta (63): the post's page to the clipboard (of your own files, the file).
    fn copy_link(&mut self, ctx: &egui::Context) {
        let Some(slide) = self.current() else { return };
        let link = if slide.viewable_website_post_url.is_empty() { slide.file_url } else { slide.viewable_website_post_url };
        ctx.copy_text(link);
        self.notice("Link copied.");
    }

    /// Beta (64): Explorer with the slide's file selected: your own file, an offline copy or a download.
    fn show_in_folder(&mut self) {
        let Some(slide) = self.current() else { return };
        let shown = self.copies_or(&slide.file_url);
        let path = if super::net::web_url(&shown).is_none() {
            std::path::PathBuf::from(shown)
        } else {
            match super::files::download_path(&self.store, &downloads::download_name(&self.store, &slide, self.pool_name().as_deref())) {
                Ok(path) => path,
                Err(e) => return self.notice(e),
            }
        };
        if !path.exists() {
            return self.notice("It isn't on this computer yet: download it first.");
        }
        use std::os::windows::process::CommandExt;
        // Explorer reads its own command line: the path in quotes after the comma.
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }

    /// Right click: the slide's whole picture to the clipboard, fetched again (the shown one is on the GPU).
    pub fn copy_picture(&self, slide: &Slide) {
        if slide.media_type == MediaType::Video {
            let _ = self.tx.send(Msg::Notice("Videos can't be copied.".into()));
            return;
        }
        let (engine, tx, url) = (self.engine.clone(), self.tx.clone(), self.copies_or(&slide.file_url));
        self.engine.rt.spawn(async move {
            let result = match media::bytes(&engine, &url).await {
                Ok(bytes) => tokio::task::spawn_blocking(move || super::clipboard::copy_picture(&bytes)).await.unwrap_or_else(|_| Err("copying failed".into())),
                Err(e) => Err(e),
            };
            let _ = tx.send(Msg::Notice(match result {
                Ok(()) => "Picture copied.".into(),
                Err(e) => format!("Couldn't copy: {e}"),
            }));
            engine.wake();
        });
    }

    /// Beta (84): the e621 post on the screen voted up (1) or down (-1); the same vote again takes it back.
    pub fn vote(&self, score: i32) {
        let Some(slide) = self.current_ref().filter(|s| s.site_id == "E621") else { return };
        let (engine, tx, id) = (self.engine.clone(), self.tx.clone(), super::slide::id_text(&slide.id));
        self.engine.rt.spawn(async move {
            let path = format!("/posts/{id}/votes.json");
            let text = match super::downloads::e621_send(&engine, reqwest::Method::POST, &path, &[("score", score.to_string())]).await {
                Ok(answer) => {
                    let now = answer["score"].as_i64().unwrap_or(0);
                    match answer["our_score"].as_i64() {
                        Some(0) => format!("Your vote is taken back: the score is {now}."),
                        Some(s) if s > 0 => format!("Voted up: the score is {now}."),
                        _ => format!("Voted down: the score is {now}."),
                    }
                }
                Err(e) => format!("Couldn't vote on e621: {e}."),
            };
            let _ = tx.send(Msg::Notice(text));
            engine.wake();
        });
    }

    /// Beta (83): the e621 post put in one of the user's sets, or taken out.
    fn toggle_in_set(&self, set: u64, post: String, add: bool) {
        let (engine, tx) = (self.engine.clone(), self.tx.clone());
        let mut sets = self.post_sets.get(&post).cloned().unwrap_or_default();
        self.engine.rt.spawn(async move {
            let path = format!("/post_sets/{set}/{}.json", if add { "add_posts" } else { "remove_posts" });
            match super::downloads::e621_send(&engine, reqwest::Method::POST, &path, &[("post_ids[]", post.clone())]).await {
                Ok(_) => {
                    sets.retain(|s| *s != set);
                    if add {
                        sets.push(set);
                    }
                    let _ = tx.send(Msg::PostSets { post, sets });
                }
                Err(e) => {
                    let _ = tx.send(Msg::Notice(format!("Couldn't change the e621 set: {e}.")));
                }
            }
            engine.wake();
        });
    }

    /// Beta (123): the slide on the screen as the desktop's wallpaper (not a video).
    pub fn set_wallpaper(&self) {
        let Some(slide) = self.current_ref() else { return };
        if slide.media_type == MediaType::Video {
            let _ = self.tx.send(Msg::Notice("A video can't be the wallpaper.".into()));
            return;
        }
        let (engine, tx, url) = (self.engine.clone(), self.tx.clone(), self.copies_or(&slide.file_url));
        self.engine.rt.spawn(async move {
            let _ = tx.send(Msg::Notice(match media::set_wallpaper(&engine, &url).await {
                Ok(()) => "It is your wallpaper now.".into(),
                Err(e) => format!("Couldn't set the wallpaper: {e}"),
            }));
            engine.wake();
        });
    }

    fn toggle_tag_search(&mut self, tag: &str) {
        let add = self.text("tagClick") == "add";
        if self.mode == Mode::Favorites {
            self.fav_filter_box = if add && !self.fav_filter_box.is_empty() { format!("{} {tag}", self.fav_filter_box) } else { tag.to_string() };
            self.apply_favorite_filter();
            self.show_mosaic = self.mosaic_first();
        } else {
            let text = if add && !self.query.is_empty() { format!("{} {tag}", self.query) } else { tag.to_string() };
            self.start_search(&text);
        }
    }

    /// The Favorites page's order (favoritesSort): newest post first unless chosen otherwise.
    pub fn apply_favorite_order(&mut self) {
        let sort = self.text("favoritesSort");
        self.fav.random = sort == "random";
        self.fav.order = if sort == "oldest" { favorites::Order::Oldest } else { favorites::Order::Newest };
    }

    pub fn apply_favorite_filter(&mut self) {
        self.fav.filter = self.fav_filter_box.trim().to_string();
        self.apply_favorite_order();
        self.rebuild_favorites();
        self.fav_view += 1;
        self.cur[Mode::Favorites as usize] = 0;
        self.shown_at = None;
    }

    pub fn open_favorites(&mut self, on: bool) {
        self.mode = if on { Mode::Favorites } else { Mode::Slideshow };
        self.show_pools = false;
        self.show_settings = false;
        self.show_mosaic = self.mosaic_first() && (on || self.search.is_some());
        self.shown_at = None;
        if on {
            self.rebuild_favorites();
        }
    }

    fn run_quick_search(&mut self, n: usize) {
        let Some(quick) = self.store.get("quickSearches").and_then(|v| v.as_array().and_then(|a| a.get(n).cloned())) else { return };
        let ids: Vec<&str> = quick["sites"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        let map: serde_json::Map<String, Value> = Site::all().iter().map(|s| (s.id().to_string(), json!(ids.contains(&s.id())))).collect();
        self.set("sitesToSearch", Value::Object(map));
        let tags = quick["tags"].as_str().unwrap_or("").trim().to_string();
        let text = if tags.is_empty() { self.query.clone() } else { tags };
        self.start_search(&text);
    }

    fn act(&mut self, ctx: &egui::Context, action: &str) {
        // Beta (126): presenting, only these keys work (and the panic key).
        if self.presenting.is_some() && !matches!(action, "present" | "previous" | "next" | "playPause" | "panic") {
            return;
        }
        match action {
            // On the mosaic Space and Enter start the slideshow (in its own window, beta 130, they play and pause it).
            "playPause" if self.on_mosaic() && !self.two_screens() => {
                if !self.list().is_empty() {
                    self.start_slideshow();
                }
            }
            // Under a page there is no slide for these to act on.
            "previous" | "next" | "back10" | "forward10" | "playPause" | "autoFit" | "openSource" | "download" | "favorite" | "toggleTags" if self.out_of_sight() => {}
            "previous" => self.move_by(-1),
            "next" => self.move_by(1),
            "back10" => self.move_by(-10),
            "forward10" => self.move_by(10),
            "playPause" => self.playing = !self.playing,
            "autoFit" if self.flag("betaFitModes") => self.next_fit_mode(),
            "autoFit" => {
                let v = !self.flag("autoFitSlide");
                self.set("autoFitSlide", json!(v));
            }
            "openSource" => self.open_source(),
            "download" => self.download_current(),
            "favorite" => self.toggle_favorite(),
            "toggleTags" => {
                self.show_tags = !self.show_tags;
                self.set("showTags", json!(self.show_tags));
            }
            // From under a page the button means the favorites, whichever list is under it.
            "openFavorites" => self.open_favorites(self.mode == Mode::Slideshow || self.show_pools || self.show_settings),
            "openSettings" => self.show_settings = !self.show_settings,
            "showInterface" => self.show_controls = !self.show_controls,
            // Back to the front page: the quick search cards (a new search starts from there as before), or the reading list read again.
            // Under a page (settings) the reading list is shown as it was, unless a setting it reads changed.
            "home" if self.reading_home() => {
                if self.on_reading() || self.mode != Mode::Slideshow || !self.search_current() {
                    self.reading_list = false;
                }
                self.open_reading();
            }
            "home" if self.hot_home() => {
                self.hot_back = 0;
                self.open_hot();
            }
            "home" => {
                self.mode = Mode::Slideshow;
                self.set_aside_search();
                self.reading_list = false;
                self.show_pools = false;
                self.show_settings = false;
                self.show_mosaic = false;
            }
            // From the settings page straight to the pools page.
            "openPools" => {
                self.show_pools = !self.show_pools || self.show_settings;
                self.show_settings = false;
            }
            "openReadingList" if self.on_reading() => {
                self.go_back();
            }
            "openReadingList" => self.open_reading(),
            "mute" => self.toggle_mute(),
            "fullscreen" => {
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
            "panic" => self.panic(ctx),
            // Beta: shuffling (also on the mosaic), the tempo, the post's link and its file.
            "shuffle" if !self.out_of_sight() || self.on_mosaic() => self.shuffle(),
            "slower" | "faster" if !self.out_of_sight() => self.change_tempo(action == "slower"),
            "seekBack" | "seekForward" if !self.out_of_sight() => self.seek_video(if action == "seekBack" { -5.0 } else { 5.0 }),
            "videoSlower" | "videoFaster" if !self.out_of_sight() => self.change_video_speed(action == "videoFaster"),
            "copyLink" if !self.out_of_sight() => self.copy_link(ctx),
            "showInFolder" if !self.out_of_sight() => self.show_in_folder(),
            "present" => self.present(ctx),
            "palette" => self.palette = if self.palette.is_some() { None } else { Some(Palette::default()) },
            "wallpaper" if !self.out_of_sight() => self.set_wallpaper(),
            "voteUp" if !self.out_of_sight() => self.vote(1),
            "voteDown" if !self.out_of_sight() => self.vote(-1),
            "openHistory" => self.open_history(),
            "unfave" if !self.out_of_sight() => self.unfave_now(),
            "undoUnfave" if !self.out_of_sight() => self.undo_unfave(),
            // Esc: the screen before; with none left, out of fullscreen.
            "back"
                if !self.go_back() && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                }
            _ => {}
        }
        ctx.request_repaint();
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.recording.is_some() || self.onboarding {
            return;
        }
        let (events, wants_text) = (ctx.input(|i| i.events.clone()), ctx.egui_wants_keyboard_input());
        // The wheel and the mouse's buttons act on the slide where it is on top: in its own window always (beta 130).
        let main = ctx.viewport_id() == egui::ViewportId::ROOT;
        let mouse = !self.covered() || !main;
        let mut pressed = self.hotkeys.pressed(&events, wants_text, mouse);
        if self.flag("betaKeyCombos") {
            hotkeys::moving_last(&mut pressed);
        }
        for action in pressed {
            if hotkeys::beta_of(action).is_none_or(|beta| self.flag(beta)) {
                self.act(ctx, action);
            }
        }
        if self.presenting.is_some() {
            return;
        }
        // Fixed keys: Enter also plays and pauses, Esc and mouse back go back, 1–0 are the quick searches.
        for event in &events {
            // Mouse back as in a browser, unless the user bound it to something.
            if let egui::Event::PointerButton { button: egui::PointerButton::Extra1, pressed: true, modifiers, .. } = event {
                if main && !modifiers.any() && !self.hotkeys.map.values().any(|c| c.contains(&203)) {
                    self.act(ctx, "back");
                }
            }
            if let egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } = event {
                match key {
                    // An open menu closes by itself on this press.
                    // A drawer swiped out goes back in first.
                    egui::Key::Escape if self.drawer_swiped => self.drawer_swiped = false,
                    // Beta (130): in the slideshow's own window Esc only leaves fullscreen; going back is this window's.
                    egui::Key::Escape if !main => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false)),
                    egui::Key::Escape if !egui::Popup::is_any_open(ctx) && !self.search_list_open() => self.act(ctx, "back"),
                    egui::Key::Enter if !wants_text && !modifiers.any() => self.act(ctx, "playPause"),
                    _ if !wants_text && !modifiers.any() && self.mode == Mode::Slideshow => {
                        let digit = match key {
                            egui::Key::Num1 => Some(0), egui::Key::Num2 => Some(1), egui::Key::Num3 => Some(2), egui::Key::Num4 => Some(3),
                            egui::Key::Num5 => Some(4), egui::Key::Num6 => Some(5), egui::Key::Num7 => Some(6), egui::Key::Num8 => Some(7),
                            egui::Key::Num9 => Some(8), egui::Key::Num0 => Some(9), _ => None,
                        };
                        if let Some(n) = digit {
                            self.run_quick_search(n);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // ---------- the slideshow clock ----------

    /// Starts the video of the slide being shown (and stops it when another kind of slide comes up).
    /// `preview`: a mosaic tile's video, played muted and looped. Its player address differs from the slide's
    /// (`PREVIEW`), so the slideshow loads the same video again with its own settings.
    fn sync_video(&mut self, wanted: Option<String>, preview: bool) {
        // Beta (131): PuryFi censors pictures only, so no video plays while it censors.
        let wanted = wanted.filter(|_| !self.flag("betaPuryfi"));
        let (mut autoplay, mut to_end, hardware) = (self.flag("videoAutoplay"), self.flag("playVideosToEnd"), self.flag("videoHwdec"));
        let (volume, mut muted) = (self.number("videoVolume"), self.flag("videoAutoMute") || self.flag("videoMuted"));
        if preview {
            (autoplay, to_end, muted) = (true, false, true);
        }
        let speed = if preview || !self.flag("betaVideoKeys") { 1.0 } else { self.video_speed };
        let Some(player) = self.video.as_mut() else { return };
        match wanted {
            Some(url) if player.url != if preview { format!("{PREVIEW}{url}") } else { url.clone() } => {
                let referer = super::net::web_url(&url).and_then(|u| super::net::referer_for(&u));
                player.set_volume(volume, muted);
                player.set_speed(speed);
                player.set_hwdec(hardware);
                player.set_proxy(super::net::proxy_for(&url));
                // A video fetched ahead starts at once; any other is read from the site as it plays.
                let file = match self.media.get(&url) {
                    Some(State::File(file)) => file.path(),
                    _ => None,
                };
                let key = super::hydrus::key_for(&self.store, &url).map(|key| format!("{}: {key}", super::hydrus::KEY_HEADER));
                // Beta (104): read from the site's other address too.
                let remote = super::net::web_url(&url).map(|u| super::net::rewrite(&self.store, u).to_string());
                player.load(file.as_deref().or(remote.as_deref()).unwrap_or(&url), referer, key.as_deref(), !to_end, autoplay);
                player.url = if preview { format!("{PREVIEW}{url}") } else { url };
            }
            None => player.stop(),
            _ => {}
        }
    }

    /// The sound output changed (headphones out, a device plugged in or out): all of MSG's sound goes off before it
    /// plays from the wrong place, and a warning stays until it is read (`audioGuard`, on unless turned off). The
    /// sound comes back with the sound button. Asked four times a second, while frames are drawn (they are while
    /// anything plays).
    fn guard_audio(&mut self) {
        if !self.flag("audioGuard") || self.audio_checked.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return;
        }
        self.audio_checked = Some(Instant::now());
        let Some(devices) = self.video.as_ref().and_then(|p| p.audio_devices()) else { return };
        let changed = self.audio_devices.as_ref().is_some_and(|before| *before != devices);
        self.audio_devices = Some(devices);
        if changed {
            self.sound_cut = true;
            self.set("videoMuted", json!(true));
            if let Some(player) = &self.video {
                player.set_volume(self.number("videoVolume"), true);
            }
            self.alert = Some("The sound output changed: a device was plugged in or out. MSG turned all its sound off, so nothing plays \
                from the wrong place. Turn it back on with the sound button."
                .into());
        }
    }

    /// How long the slide has been shown while the slideshow played. Its clock stands while the slideshow is
    /// paused, so after a pause the time left, and the slow movement over it, go on from where they were.
    fn slide_clock(&self) -> Option<Duration> {
        Some(self.clock_stopped.unwrap_or_else(Instant::now).saturating_duration_since(self.shown_at?))
    }

    fn tick(&mut self, ctx: &egui::Context) {
        self.guard_audio();
        self.resume_pool();
        match (self.playing, self.clock_stopped) {
            (false, None) => self.clock_stopped = Some(Instant::now()),
            (true, Some(stopped)) => {
                if let Some(shown) = self.shown_at.as_mut() {
                    *shown = resumed(*shown, stopped, Instant::now());
                }
                self.clock_stopped = None;
            }
            _ => {}
        }
        // A page over the slideshow: the video stops and the slide's clock starts over afterwards.
        let current = if self.out_of_sight() { None } else { self.current() };
        let wanted = current.as_ref().filter(|s| s.media_type == MediaType::Video).map(|s| self.shown_url(s));
        // Only while the mosaic is the page on top; it asks again on every frame it is drawn.
        let preview = self.preview_video.take().filter(|_| self.show_mosaic && !self.show_settings && !self.show_pools);
        let previewing = wanted.is_none() && preview.is_some();
        self.sync_video(wanted.or(preview), previewing);
        let Some(slide) = current else {
            self.shown_index = None;
            return;
        };
        let here = (self.mode, self.idx());
        if self.shown_index != Some(here) {
            self.shown_index = Some(here);
            self.shown_at = None;
            if self.flag("slideTick") && !self.sound_cut {
                crate::tick::play();
            }
            self.note_pool_place(&slide);
        }
        let is_video = slide.media_type == MediaType::Video;
        let url = self.shown_url(&slide);
        let settled = if is_video {
            true
        } else {
            matches!(self.media.get(&url), Some(State::Ready(_) | State::Failed(_)))
        };
        if settled && self.shown_at.is_none() {
            self.shown_at = Some(Instant::now());
        }
        // Beta (55, 56): looked at for a second in the slideshow (not a private session's, not the screensaver's).
        if self.flag("betaSeen") && !self.out_of_sight() && !self.flag("betaPrivate") && self.saver.is_none() && self.noted.as_ref() != Some(&slide.key()) {
            match self.shown_at.map(|at| at.elapsed()) {
                Some(shown) if shown >= Duration::from_secs(1) => {
                    self.noted = Some(slide.key());
                    self.viewed.add(post_key(&slide), &slide);
                    self.viewed_changed.get_or_insert_with(Instant::now);
                }
                Some(shown) => ctx.request_repaint_after(Duration::from_secs(1) - shown),
                None => {}
            }
        }
        // A picture that can't be loaded is passed over after a moment, playing or not, the way the last move went,
        // and the reason is told. A run of them (offline, a site down) stops after SKIP_RUN.
        let broken = match self.media.get(&url) {
            Some(State::Failed(e)) if !is_video => Some(e.trim().to_string()),
            _ => None,
        };
        match (broken, self.shown_at) {
            (Some(e), Some(at)) if self.skipped < SKIP_RUN => {
                if at.elapsed() >= Duration::from_secs(1) {
                    self.skipped += 1;
                    self.notice(format!("Skipped a picture that couldn't be loaded ({e})."));
                    self.move_by(if self.idx() == 0 { 1 } else { self.step });
                } else {
                    ctx.request_repaint_after(Duration::from_secs(1) - at.elapsed());
                }
                return;
            }
            (None, Some(_)) => self.skipped = 0,
            _ => {}
        }
        if !self.playing {
            return;
        }
        let Some(clock) = self.slide_clock() else { return };
        // A video that is played to the end moves on when it has ended.
        if is_video && self.flag("playVideosToEnd") {
            if let Some(player) = &mut self.video {
                // Right after a load mpv still answers for the previous file (or for none), so the first moment doesn't count.
                if player.status().ended && clock >= Duration::from_secs(1) {
                    // Stopped, so a video that comes after itself (the only one in the list) starts over.
                    player.stop();
                    self.move_by(1);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(300));
                }
                return;
            }
        }
        let wait = Duration::from_secs_f64(self.slide_seconds(&slide, &url));
        if clock >= wait {
            self.move_by(1);
        } else {
            ctx.request_repaint_after(wait - clock);
        }
    }

    /// How long the slide stays while the slideshow plays: the tempo, and with the betas the picture's own time.
    fn slide_seconds(&mut self, slide: &Slide, url: &str) -> f64 {
        let mut wait = self.number("secondsPerSlide").max(1.0);
        // Beta (34): a comic page or text twice as long, and a gif to the end of its animation (whole times through).
        if self.flag("betaSlideTime") {
            const READING: [&str; 5] = ["comic", "dialogue", "text", "4koma", "speech_bubble"];
            if !slide.pools.is_empty() || slide.tags.split_whitespace().any(|t| READING.contains(&t)) {
                wait *= 2.0;
            }
            if let Some(State::Ready(picture)) = self.media.get(url).filter(|_| slide.media_type == MediaType::Gif) {
                let length = picture.length().as_secs_f64();
                if length > 0.0 {
                    wait = (wait / length).ceil() * length;
                }
            }
        }
        // Beta (41): two pages on the screen, the time of two.
        if self.spread {
            wait *= 2.0;
        }
        // Beta (39): a long picture as long as it takes to go down it.
        if let Some(ratio) = self.long_picture(slide, url) {
            wait *= (ratio / 1.5).max(1.0);
        }
        wait
    }

    /// Beta (39): how many times its width a long picture is (2.5 or more), from the picture once it is here.
    fn long_picture(&mut self, slide: &Slide, url: &str) -> Option<f64> {
        if !self.flag("betaLongImages") || slide.media_type == MediaType::Video {
            return None;
        }
        let (w, h) = match self.media.get(url) {
            Some(State::Ready(p)) => (p.size[0] as f64, p.size[1] as f64),
            _ => (slide.width as f64, slide.height as f64),
        };
        (w > 0.0 && h >= 2.5 * w).then(|| h / w)
    }

    fn preload(&mut self) {
        // What is under a page waits: the mosaic asks for its own pictures, and these would hold them up.
        if self.out_of_sight() {
            return;
        }
        let i = self.idx();
        let wanted: Vec<(String, String)> = self
            .list()
            .iter()
            .enumerate()
            // A few behind too, for going back after opening a post from the mosaic.
            .skip(i.saturating_sub(BEHIND))
            .take(AHEAD + BEHIND)
            .map(|(n, s)| (if n < i + 4 && s.media_type != MediaType::Video { self.shown_url(s) } else { String::new() }, self.copies_or(&s.preview_file_url)))
            .collect();
        for (full, preview) in wanted {
            self.media.request(&self.engine, &full);
            self.media.request(&self.engine, &media::thumb(&preview));
        }
        // The next videos come ahead of their turn; the one on the screen is mpv's. (None while PuryFi censors.)
        // The data saver (beta 48) loads a video only when it is on the screen.
        let ahead = if self.flag("betaDataSaver") { 0 } else { 3 };
        let videos: Vec<String> = self.list().iter().skip(i + 1).take(ahead).filter(|s| s.media_type == MediaType::Video && !self.flag("betaPuryfi")).map(|s| self.shown_url(s)).collect();
        for url in videos.iter().filter(|url| super::net::web_url(url).is_some()) {
            self.media.request_video(&self.engine, url);
        }
        if self.mode == Mode::Slideshow && self.search.as_ref().is_some_and(|s| s.has_more() && s.slides.len() < i + 25) {
            self.load_more();
        }
    }

    // ---------- drawing ----------

    /// One row: the buttons are laid out from the right end, and the search box takes the width that is left.
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        // One height for every control, and the row that tall from the start: a row grows only after its first items
        // are placed, and those would stay higher than the rest.
        ui.spacing_mut().interact_size.y = 32.0;
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if self.mode == Mode::Slideshow && !self.show_pools && !self.show_settings {
                self.sites_menu(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.show_pools {
                    return self.pools_bar(ui);
                }
                if self.on_home() {
                    self.home_switch(ui);
                }
                if self.on_hot() && self.flag("betaHotDays") {
                    self.hot_steps(ui);
                }
                if self.mode == Mode::Slideshow {
                    self.search_extras(ui);
                    self.search_field(ui);
                } else {
                    self.favorites_extras(ui);
                    self.favorites_field(ui);
                }
            });
        });
    }

    /// In a narrow window the toolbar's buttons are icons only.
    pub fn compact(&self, ui: &egui::Ui) -> bool {
        ui.ctx().content_rect().width() < 900.0
    }

    /// The two forms of the front page; the choice is the Front page setting.
    fn home_switch(&mut self, ui: &mut egui::Ui) {
        let chosen = if self.on_reading() { 0 } else if self.on_hot() { 1 } else { 2 };
        let names = if self.compact(ui) { [(icon::MOSAIC, ""), (icon::HOT, ""), (icon::SAVED, "")] } else { [(icon::MOSAIC, "Mosaic"), (icon::HOT, "Hottest"), (icon::SAVED, "Saved searches")] };
        if let Some(n) = theme::segmented(ui, &names, chosen) {
            if n != chosen {
                self.set("frontPage", json!(FRONT_PAGES[n]));
                self.act(&ui.ctx().clone(), "home");
            }
        }
    }

    /// Follow or Save pool, and the sort menu. Right to left in the toolbar, left to right in the drawer.
    fn search_extras(&mut self, ui: &mut egui::Ui) {
        if let Some(pool) = self.search.as_ref().and_then(|s| s.pool()) {
            if theme::button(ui, (theme::glyph(icon::FOLLOW, 14.0), "Save pool")).clicked() {
                let cover = self.search.as_ref().and_then(|s| s.slides.first().map(|x| x.preview_file_url.clone())).unwrap_or_default();
                self.save_pool(pool.0, pool.1, pool.2, cover);
            }
        } else if let Some(tags) = self.search.as_ref().map(|s| s.text.clone()).filter(|t| !t.is_empty() && !self.reading_list && !t.starts_with(HOT_QUERY) && t != HISTORY) {
            // The artist page (beta 29) has a Follow of its own.
            if self.artist_page().is_none() {
                let following = session::following(&self.store).iter().any(|(t, _, _)| *t == tags);
                let word = if self.compact(ui) { "" } else if following { "Following" } else { "Follow" };
                let text = (theme::glyph(if following { icon::FOLLOWING } else { icon::FOLLOW }, 14.0), word);
                if theme::button(ui, text).on_hover_text("The reading list shows the newest posts of what you follow.").clicked() {
                    self.toggle_follow(&tags, None);
                }
            }
        }
        if self.flag("searchSortMenu") {
            self.sort_menu(ui);
        }
    }

    /// The search box with its buttons, right to left: the box takes the width that is left.
    fn search_field(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let field = egui::Id::new("search box");
        let search = theme::icon_button(ui, icon::SEARCH, "Search", false).clicked();
        // The list is read only while it is open.
        let has_history = self.store.with("searchHistory", |v| v.and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
        let history: Vec<String> = if self.suggest.history {
            self.store.with("searchHistory", |v| v.and_then(Value::as_array).map(|a| a.iter().rev().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default())
        } else {
            vec![]
        };
        let history_button = has_history.then(|| theme::icon_button(ui, icon::HISTORY, "Earlier searches", self.suggest.history));
        if history_button.as_ref().is_some_and(|b| b.clicked()) {
            let open = !self.suggest.history;
            self.close_search_list();
            self.suggest.history = open;
        }
        // The keys of the list go first, or the box would use them.
        let count = self.suggest.tags.len();
        let mut chosen = None;
        if count > 0 {
            let (down, up) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)));
            let picked = self.suggest.picked;
            if down {
                self.suggest.picked = Some(picked.map_or(0, |n| (n + 1) % count));
            }
            if up {
                self.suggest.picked = Some(picked.map_or(count - 1, |n| (n + count - 1) % count));
            }
            if self.suggest.picked.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                chosen = self.suggest.picked;
            }
        }
        if self.search_list_open() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.close_search_list();
        }
        if let Some(n) = chosen {
            self.take_suggestion(&ctx, field, n);
        }
        let mut query = std::mem::take(&mut self.query);
        let response = ui.add(egui::TextEdit::singleline(&mut query).id(field).hint_text("Search tags…").desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 7)));
        self.query = query;
        if response.changed() {
            self.word_typed();
        }
        self.ask_for_tags(&ctx);
        // The list opens under the box, as its continuation.
        let (mut clicked, mut earlier) = (None, None);
        if self.search_list_open() {
            let t = tok(&ctx);
            let width = response.rect.width();
            let tags = self.suggest.tags.clone();
            let picked = self.suggest.picked;
            let list = egui::Area::new(egui::Id::new("search list")).order(egui::Order::Foreground).fixed_pos(response.rect.left_bottom() + Vec2::new(0.0, theme::S1)).show(&ctx, |ui| {
                egui::Frame::popup(ui.style()).fill(t.raised).show(ui, |ui| {
                    ui.set_width(width - 14.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if !tags.is_empty() {
                        for (n, (tag, posts)) in tags.iter().enumerate() {
                            if theme::drop_row(ui, &tag.replace('_', " "), &posts.to_string(), picked == Some(n)).clicked() {
                                clicked = Some(n);
                            }
                        }
                    } else {
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for item in history.iter().take(40) {
                                if theme::drop_row(ui, item, "", false).clicked() {
                                    earlier = Some(item.clone());
                                }
                            }
                        });
                    }
                });
            });
            let clicked_elsewhere = ctx.input(|i| i.pointer.any_click()) && !list.response.contains_pointer() && !response.contains_pointer() && !history_button.as_ref().is_some_and(|b| b.contains_pointer());
            if self.suggest.history && clicked_elsewhere {
                self.suggest.history = false;
            }
        }
        if let Some(n) = clicked {
            self.take_suggestion(&ctx, field, n);
            ctx.memory_mut(|m| m.request_focus(field));
        } else if response.lost_focus() && !self.suggest.history {
            self.close_search_list();
        }
        let enter = response.lost_focus() && clicked.is_none() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if let Some(item) = earlier {
            self.start_search(&item);
        } else if search || enter {
            let text = self.query.clone();
            self.start_search(&text);
        }
    }

    fn search_list_open(&self) -> bool {
        self.suggest.history || !self.suggest.tags.is_empty()
    }

    fn close_search_list(&mut self) {
        // Answers still on their way no longer count.
        self.suggest = Suggest { token: self.suggest.token + 1, ..Suggest::default() };
    }

    /// The tag in place of the word being typed, and the cursor after it: Enter now searches.
    fn take_suggestion(&mut self, ctx: &egui::Context, field: egui::Id, n: usize) {
        let Some((tag, _)) = self.suggest.tags.get(n).cloned() else { return };
        self.query = with_tag(&self.query, &tag);
        self.close_search_list();
        if let Some(mut state) = egui::TextEdit::load_state(ctx, field) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(self.query.chars().count()))));
            state.store(ctx, field);
        }
    }

    fn word_typed(&mut self) {
        let word = typed_word(&self.query);
        self.suggest.token += 1;
        self.suggest.picked = None;
        self.suggest.history = false;
        // The old list stays until the new one comes, so that it doesn't blink at every key.
        match word.filter(|w| w.chars().count() >= 2 && !w.contains(':')) {
            Some(word) => self.suggest.waiting = Some((word.to_lowercase(), Instant::now())),
            None => {
                self.suggest.tags.clear();
                self.suggest.waiting = None;
            }
        }
    }

    fn ask_for_tags(&mut self, ctx: &egui::Context) {
        let Some((word, since)) = self.suggest.waiting.clone() else { return };
        if since.elapsed() < SUGGEST_WAIT {
            // A timed repaint brings one frame, and this is the frame that asks.
            ctx.request_repaint_after(SUGGEST_WAIT - since.elapsed());
            return;
        }
        self.suggest.waiting = None;
        if !self.flag("offlineMode") {
            session::suggest_tags(&self.engine, self.tx.clone(), session::ticked_sites(&self.store), word, self.suggest.token);
        }
    }

    /// The toolbar floating over the top of a page: what scrolls under it shows through the glass.
    fn toolbar(&mut self, ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let width = rect.width() - RAIL_SPACE - theme::S2;
        egui::Area::new(egui::Id::new("toolbar")).order(egui::Order::Middle).fixed_pos(egui::pos2(rect.left() + RAIL_SPACE, rect.top() + theme::S2)).show(ctx, |ui| {
            glass::card(ui, glass::bar(ctx), egui::Margin::same(6), |ui| {
                ui.set_width(width - 12.0);
                ui.set_min_height(32.0);
                self.top_bar(ui);
            });
        });
    }

    /// The pages, on a glass card down the left edge of the window. The one open is marked.
    fn rail(&mut self, ui: &mut egui::Ui) {
        const ITEM: f32 = 56.0;
        let ctx = ui.ctx().clone();
        let t = tok(&ctx);
        let column = ui.max_rect();
        let card = egui::Rect::from_min_max(column.min + Vec2::splat(RAIL_MARGIN), egui::pos2(column.left() + RAIL_MARGIN + RAIL_W, column.bottom() - RAIL_MARGIN));
        glass::panel(ui, card, glass::bar(&ctx));
        let logo = egui::Rect::from_center_size(egui::pos2(card.center().x, card.top() + 24.0), Vec2::new(66.0, 44.0));
        logo::paint(ui.painter(), logo, logo::angle(&ctx, self.flag("spinLogo"), ui.rect_contains_pointer(card)), t);
        let (settings, pools) = (self.show_settings, self.show_pools && !self.show_settings);
        let favorites = self.mode == Mode::Favorites && !pools && !settings;
        let mut items = vec![(icon::HOME, "Home", "home", self.on_home()), (icon::POOLS, "Pools", "openPools", pools), (icon::HEART, "Favorites", "openFavorites", favorites)];
        // Beta (56).
        if self.flag("betaSeen") {
            items.push((icon::HISTORY, "History", "openHistory", self.on_history()));
        }
        items.push((icon::SETTINGS, "Settings", "openSettings", settings));
        let last = items.len() - 1;
        let place = |n: usize| {
            let top = if n == last { card.bottom() - ITEM - 6.0 } else { card.top() + 48.0 + n as f32 * ITEM };
            egui::Rect::from_min_size(egui::pos2(card.left() + 4.0, top), Vec2::new(RAIL_W - 8.0, ITEM))
        };
        // The mark slides from page to page.
        if let Some(n) = items.iter().position(|i| i.3) {
            let y = ctx.animate_value_with_time(egui::Id::new("rail mark"), place(n).top(), theme::smooth());
            ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(place(n).left(), y), place(n).size()).shrink(2.0), theme::RADIUS_M, t.press);
        }
        for (n, (glyph, label, action, on)) in items.into_iter().enumerate() {
            if theme::rail_item(ui, place(n), glyph, label, on).clicked() {
                self.act(&ctx, action);
            }
        }
        // Beta (31): how many saved pools have new pages, on the Pools button.
        let new = if self.flag("betaPoolPages") { self.pools_with_new_pages() } else { 0 };
        if new > 0 {
            let text = if new > 9 { "9+".to_string() } else { new.to_string() };
            let at = egui::Rect::from_center_size(egui::pos2(place(1).center().x + 14.0, place(1).top() + 11.0), Vec2::new(if new > 9 { 22.0 } else { 16.0 }, 16.0));
            ui.painter().rect_filled(at, 8.0, t.accent);
            ui.painter().text(at.center(), egui::Align2::CENTER_CENTER, text, theme::semibold(10.5), Color32::BLACK);
        }
    }

    /// Beta (31): the saved pools that have pages added after they were saved or last opened (as e621 told this run).
    pub fn pools_with_new_pages(&self) -> usize {
        if self.pool_counts.is_empty() {
            return 0;
        }
        let saved = self.store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        saved.iter().filter(|p| p["id"].as_u64().and_then(|id| self.pool_counts.get(&id)).is_some_and(|now| *now as u64 > p["count"].as_u64().unwrap_or(0))).count()
    }

    /// Beta (31): asks e621 once a run how many pages the saved pools have now.
    pub fn ask_pool_counts(&mut self) {
        if !self.pool_counts_asked {
            self.pool_counts_asked = true;
            let ids = session::saved_pools(&self.store).iter().filter_map(|p| p["id"].as_u64()).collect();
            session::pool_counts(&self.engine, self.tx.clone(), ids);
        }
    }

    /// Behind everything: the picture being looked at, blurred and dimmed, so that the glass has something to show.
    /// Without one, the window's own colour and a faint glow.
    fn ambient(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let ctx = ui.ctx().clone();
        let t = tok(&ctx);
        ui.painter().rect_filled(rect, 0.0, t.base);
        ui.painter().circle_filled(egui::pos2(rect.right() - rect.width() * 0.2, rect.top()), rect.height() * 0.45, t.accent.gamma_multiply(0.16));
        ui.painter().circle_filled(egui::pos2(rect.left() + rect.width() * 0.15, rect.bottom()), rect.height() * 0.4, t.lavender.gamma_multiply(0.10));
        // Under the settings and the pools the last one stays. With two screens (beta 130) both windows have the
        // slideshow's picture, so that they don't take turns.
        let two = self.two_screens();
        if two || !self.show_settings && !self.show_pools {
            // On the mosaic its first picture (on the saved searches the first cover), in the slideshow the one showing.
            let shown = if self.show_mosaic && !two { self.list().first() } else { self.current_ref().or(self.covers.get(&self.first_cover)) };
            if let Some(url) = shown.map(|s| media::thumb(&self.copies_or(&s.preview_file_url))) {
                self.media.request(&self.engine, &url);
                if url != self.ambient.0 && matches!(self.media.get(&url), Some(State::Ready(_))) {
                    self.ambient = (url, std::mem::take(&mut self.ambient.0), Instant::now());
                }
            }
        }
        let k = if theme::fade() > 0.0 { (self.ambient.2.elapsed().as_secs_f32() / theme::fade()).min(1.0) } else { 1.0 };
        if k < 1.0 {
            ctx.request_repaint();
        }
        let (now, was) = (self.ambient.0.clone(), self.ambient.1.clone());
        for (url, alpha) in [(was, 1.0), (now, k)] {
            if let Some(State::Ready(p)) = self.media.get(&url) {
                let (w, h) = (p.size[0] as f32, p.size[1] as f32);
                let scale = (rect.width() / w).max(rect.height() / h);
                let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(p.frames[0].texture.id(), egui::Rect::from_center_size(rect.center(), Vec2::new(w, h) * scale), whole, Color32::WHITE.gamma_multiply(alpha));
            }
        }
        ui.painter().add(glass::frost(&ctx, rect, glass::Look { radius: 0.0, tint: t.ambient, passes: 6 }, 1.0));
    }

    /// The sites to list: those of a beta only with its switch on.
    pub fn sites_shown(&self) -> Vec<Site> {
        Site::all().into_iter().filter(|s| s.beta().is_none_or(|beta| self.flag(beta))).collect()
    }

    fn sites_menu(&mut self, ui: &mut egui::Ui) {
        let compact = self.compact(ui);
        let shine = ui.menu_button((theme::glyph(icon::SITES, 14.0), if compact { "" } else { "Sites" }), |ui| {
            let ticked = session::ticked_sites(&self.store);
            for site in self.sites_shown() {
                let mut on = ticked.contains(&site);
                if ui.checkbox(&mut on, site.name()).changed() {
                    let map: serde_json::Map<String, Value> = Site::all().iter().map(|s| (s.id().to_string(), json!(if *s == site { on } else { ticked.contains(s) }))).collect();
                    self.set("sitesToSearch", Value::Object(map));
                }
            }
        });
        theme::shine(ui, &shine.response);
        let shine = ui.menu_button((theme::glyph(icon::FILTERS, 14.0), if compact { "" } else { "Filters" }), |ui| {
            for (key, label) in [
                ("includeImages", "Images"), ("includeGifs", "GIFs"), ("includeWebms", "Videos"),
                ("includeSafe", "Safe"), ("includeQuestionable", "Questionable"), ("includeExplicit", "Explicit"),
                ("includeDupes", "Include duplicates"),
            ] {
                let mut on = self.flag(key);
                if ui.checkbox(&mut on, label).changed() {
                    self.set(key, json!(on));
                }
            }
            ui.label(RichText::new("Applies to the next search.").weak());
        });
        theme::shine(ui, &shine.response);
    }

    fn sort_menu(&mut self, ui: &mut egui::Ui) {
        let current = self.text("searchSort");
        let names = [("", "Default"), ("order:id_desc", "Newest"), ("order:id_asc", "Oldest"), ("order:score_desc", "Highest score"), ("order:score_asc", "Lowest score")];
        let label = names.iter().find(|(v, _)| *v == current).map(|(_, l)| *l).unwrap_or("Default");
        let shine = egui::ComboBox::from_id_salt("sort").selected_text(label).show_ui(ui, |ui| {
            for (value, name) in names {
                if ui.selectable_label(current == value, name).clicked() {
                    self.set("searchSort", json!(value));
                    // The term is set in the box in place of typing it.
                    let plain: Vec<&str> = self.query.split_whitespace().filter(|w| !w.to_lowercase().starts_with("order:") && !w.to_lowercase().starts_with("sort:")).collect();
                    self.query = if value.is_empty() { plain.join(" ") } else { format!("{} {value}", plain.join(" ")).trim().to_string() };
                }
            }
        });
        theme::shine(ui, &shine.response);
    }

    /// How many are shown, the site and Random.
    fn favorites_extras(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(format!("{} shown", self.fav.view.len())).small().weak());
        let counts = self.fav.site_counts();
        let selected = self.fav.site.clone();
        let deleted = if self.flag("betaDeleted") { self.fav.items.iter().filter(|s| s.deleted).count() } else { 0 };
        let label = match selected.as_ref().and_then(|s| Site::from_id(s)) {
            _ if self.fav_deleted_only => "Deleted on the site".to_string(),
            Some(site) => site.name().to_string(),
            None => format!("All sites ({})", self.fav.items.len()),
        };
        let shine = egui::ComboBox::from_id_salt("favsite").selected_text(label).show_ui(ui, |ui| {
            if ui.selectable_label(selected.is_none() && !self.fav_deleted_only, format!("All sites ({})", self.fav.items.len())).clicked() {
                self.fav.site = None;
                self.fav_deleted_only = false;
                self.apply_favorite_filter();
            }
            for (id, n) in counts {
                let name = Site::from_id(&id).map(|s| s.name().to_string()).unwrap_or_else(|| id.clone());
                if ui.selectable_label(selected.as_deref() == Some(id.as_str()) && !self.fav_deleted_only, format!("{name} ({n})")).clicked() {
                    self.fav.site = Some(id);
                    self.fav_deleted_only = false;
                    self.apply_favorite_filter();
                }
            }
            // Beta (86): those deleted on their site since.
            if deleted > 0 && ui.selectable_label(self.fav_deleted_only, format!("Deleted on the site ({deleted})")).clicked() {
                self.fav.site = None;
                self.fav_deleted_only = true;
                self.apply_favorite_filter();
            }
        });
        theme::shine(ui, &shine.response);
        // Beta (82): the favorites of one collection.
        let collections = self.collections();
        if self.flag("betaCollections") && !collections.is_empty() {
            let label = self.fav_collection.clone().unwrap_or_else(|| "All favorites".into());
            let mut chosen = None;
            let shine = egui::ComboBox::from_id_salt("favcollection").selected_text(label).show_ui(ui, |ui| {
                if ui.selectable_label(self.fav_collection.is_none(), "All favorites").clicked() {
                    chosen = Some(None);
                }
                for (name, posts) in &collections {
                    if ui.selectable_label(self.fav_collection.as_ref() == Some(name), format!("{name} ({})", posts.len())).clicked() {
                        chosen = Some(Some(name.clone()));
                    }
                }
            });
            theme::shine(ui, &shine.response);
            if let Some(collection) = chosen {
                self.fav_collection = collection;
                self.apply_favorite_filter();
            }
        }
        let sort = self.text("favoritesSort");
        let names = [("newest", "Newest"), ("random", "Random"), ("oldest", "Oldest")];
        let label = names.iter().find(|(v, _)| *v == sort).map_or("Newest", |(_, n)| *n);
        let shine = egui::ComboBox::from_id_salt("favsort").selected_text(label).show_ui(ui, |ui| {
            for (value, name) in names {
                if ui.selectable_label(label == name, name).clicked() {
                    self.set("favoritesSort", json!(value));
                    self.apply_favorite_filter();
                }
            }
        });
        theme::shine(ui, &shine.response);
    }

    /// The filter box with its button, right to left.
    fn favorites_field(&mut self, ui: &mut egui::Ui) {
        let filter_clicked = theme::icon_button(ui, icon::SEARCH, "Filter", false).clicked();
        let mut filter = std::mem::take(&mut self.fav_filter_box);
        let response = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter by tags (-tag, ~tag, tag*)").desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 7)));
        self.fav_filter_box = filter;
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if filter_clicked || enter {
            self.apply_favorite_filter();
        }
    }

    /// The strip of the next slides: 4:3, as high as its top edge is dragged.
    fn thumb_strip(&mut self, ui: &mut egui::Ui) {
        let i = self.idx();
        let size = Vec2::new(4.0 / 3.0, 1.0) * self.number("thumbHeight") as f32;
        // As many as fit (and two more, for the scrolling), so only those are loaded.
        let fit = (ui.available_width() / (size.x + 8.0)).ceil() as usize + 2;
        let thumbs: Vec<(usize, String)> = self.list().iter().enumerate().skip(i + 1).take(fit).map(|(n, s)| (n, s.preview_file_url.clone())).collect();
        if thumbs.is_empty() {
            // The last slide: the same room, so that the buttons stay where they are.
            ui.add_space(6.0 + ui.spacing().item_spacing.y + size.y);
            return;
        }
        // The top edge is dragged like a window's edge; a short line in its middle shows where.
        let (edge, drag) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::drag());
        let active = drag.hovered() || drag.dragged();
        if active {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        let t = tok(ui.ctx());
        ui.painter().hline(edge.center().x - 20.0..=edge.center().x + 20.0, edge.center().y, egui::Stroke::new(2.0, if active { t.accent } else { t.hairline }));
        if drag.dragged() {
            let most = (ui.ctx().content_rect().height() / 2.0).max(24.0);
            self.set("thumbHeight", json!((size.y - drag.drag_delta().y).clamp(24.0, most)));
        }
        let mut jump = None;
        egui::ScrollArea::horizontal().id_salt("thumbs").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (n, url) in &thumbs {
                    let url = media::thumb(&self.copies_or(url));
                    // Also asks for what is missing (the list may have grown); a thumbnail in use is not let go.
                    self.media.request(&self.engine, &url);
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    ui.painter().rect_filled(rect, theme::RADIUS_S, t.control);
                    if let Some(State::Ready(p)) = self.media.get(&url) {
                        paint_fit(ui, rect, &p.frames[0].texture, p.size, if response.hovered() { 1.0 } else { 0.85 }, theme::RADIUS_S as f32);
                    }
                    if response.clicked() {
                        jump = Some(*n);
                    }
                }
            });
        });
        if let Some(n) = jump {
            self.set_idx(n);
        }
    }

    /// The buttons of the slideshow and of the video on the screen, floating over the picture in small parts. They go
    /// away a moment after the pointer stops (with the pointer), unless the pointer is on them or the video is paused.
    /// Beta (42): who made it, its score, its day and its place in the list, in the slideshow's top corner.
    /// Beta (120): the palette's rows that have all the typed words: the actions (with their first key), History, the
    /// settings' sections and the saved searches; and last, a search for what was typed.
    fn palette_rows(&self, text: &str) -> Vec<(String, String, Command)> {
        let mut rows: Vec<(String, String, Command)> = hotkeys::ACTIONS
            .iter()
            .filter(|a| a.id != "palette" && hotkeys::beta_of(a.id).is_none_or(|beta| self.flag(beta)))
            .map(|a| (a.label.to_string(), self.hotkeys.map[a.id].first().map(|c| hotkeys::label(*c)).unwrap_or_default(), Command::Act(a.id)))
            .collect();
        if self.flag("betaSeen") {
            rows.push(("History".into(), String::new(), Command::Act("openHistory")));
        }
        rows.extend(super::settings_ui::TABS.iter().map(|(_, _, name)| (format!("Settings › {name}"), String::new(), Command::Tab(name))));
        let quick: Vec<Value> = self.store.get("quickSearches").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        for (n, q) in quick.iter().enumerate().filter(|(_, q)| q["sites"].as_array().is_some_and(|s| !s.is_empty())) {
            let tags = q["tags"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("what is in the box");
            rows.push((format!("Saved search {}: {tags}", (n + 1) % 10), format!("{}", (n + 1) % 10), Command::Saved(n)));
        }
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        rows.retain(|(label, _, _)| words.iter().all(|w| label.to_lowercase().contains(w.as_str())));
        if !words.is_empty() {
            rows.push((format!("Search: {}", text.trim()), String::new(), Command::Search(text.trim().into())));
        }
        rows
    }

    /// Beta (120): the palette's keys, read before the hotkeys: arrows pick a row, Enter runs it, Esc closes.
    fn palette_keys(&mut self, ctx: &egui::Context) {
        let Some(palette) = self.palette.as_mut() else { return };
        let key = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        let (up, down, enter, esc) = (key(egui::Key::ArrowUp), key(egui::Key::ArrowDown), key(egui::Key::Enter), key(egui::Key::Escape));
        if esc {
            self.palette = None;
            return;
        }
        palette.picked = if up { palette.picked.saturating_sub(1) } else { palette.picked + down as usize };
        if enter {
            let (text, picked) = (palette.text.clone(), palette.picked);
            if let Some((_, _, command)) = self.palette_rows(&text).into_iter().nth(picked) {
                self.run_command(ctx, command);
            }
        }
    }

    fn run_command(&mut self, ctx: &egui::Context, command: Command) {
        self.palette = None;
        match command {
            Command::Act(action) => self.act(ctx, action),
            Command::Tab(name) => {
                self.show_settings = true;
                self.open_tab(name);
            }
            Command::Saved(n) => self.run_quick_search(n),
            Command::Search(text) => self.start_search(&text),
        }
    }

    /// Beta (120): the command palette over everything, at the top: a box and the rows that match it.
    fn palette(&mut self, ctx: &egui::Context) {
        let Some(mut palette) = self.palette.take() else { return };
        let rows = self.palette_rows(&palette.text);
        palette.picked = palette.picked.min(rows.len().saturating_sub(1));
        let t = tok(ctx);
        let width = 560.0f32.min(ctx.content_rect().width() - 2.0 * theme::S3);
        let mut run = None;
        let area = egui::Area::new(egui::Id::new("palette")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 72.0)).show(ctx, |ui| {
            let frame = egui::Frame::NONE.fill(t.surface).stroke(egui::Stroke::new(1.0, t.hairline)).corner_radius(theme::RADIUS_L).inner_margin(egui::Margin::same(10));
            frame.shadow(egui::Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(120) }).show(ui, |ui| {
                ui.set_width(width);
                let hint = "An action, a page, a settings section or a search";
                let field = ui.add(egui::TextEdit::singleline(&mut palette.text).hint_text(hint).font(theme::medium(15.0)).desired_width(f32::INFINITY));
                if !palette.focused {
                    field.request_focus();
                    palette.focused = true;
                }
                if field.changed() {
                    palette.picked = 0;
                }
                ui.add_space(theme::S1);
                // Ten rows at most, the picked one among them. (A scroll area would keep the height the area had
                // last time: egui gives an area's content the room of its last size.)
                const SHOWN: usize = 10;
                let first = palette.picked.saturating_sub(SHOWN - 1);
                for (n, (label, key, command)) in rows.iter().enumerate().skip(first).take(SHOWN) {
                    if theme::drop_row(ui, label, key, n == palette.picked).clicked() {
                        run = Some(command.clone());
                    }
                }
                if rows.len() > SHOWN {
                    ui.label(RichText::new(format!("{} more: type to narrow", rows.len() - SHOWN)).font(theme::medium(11.5)).color(t.muted));
                }
            });
        });
        if let Some(command) = run {
            self.run_command(ctx, command);
        } else if !area.response.clicked_elsewhere() {
            self.palette = Some(palette);
        }
    }

    fn info_line(&self, ctx: &egui::Context) {
        let Some(slide) = self.current_ref() else { return };
        let mut parts: Vec<String> = super::settings_ui::artist_of(slide).map(|a| a.replace('_', " ")).into_iter().collect();
        if !matches!(slide.site_id.as_str(), "LOCL" | "HYDR" | "PAHE" | "INKB") {
            parts.push(format!("score {}", slide.score));
        }
        if let Some(day) = chrono::DateTime::from_timestamp(slide.timestamp(), 0).filter(|_| slide.timestamp() > 0) {
            parts.push(day.with_timezone(&chrono::Local).format("%-d %b %Y").to_string());
        }
        let more = self.mode == Mode::Slideshow && self.search.as_ref().is_some_and(|s| s.has_more());
        parts.push(format!("{} / {}{}", self.idx() + 1, self.list().len(), if more { "+" } else { "" }));
        let place = ctx.content_rect().min + Vec2::splat(12.0);
        egui::Area::new(egui::Id::new("info line")).order(egui::Order::Middle).fixed_pos(place).interactable(false).show(ctx, |ui| {
            egui::Frame::NONE.fill(Color32::from_black_alpha(150)).corner_radius(theme::RADIUS_S).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(parts.join("  ·  ")).font(theme::medium(12.5)).color(Color32::WHITE)).extend());
            });
        });
    }

    fn player(&mut self, ctx: &egui::Context) {
        let area = ctx.content_rect();
        let (idle, pointer) = ctx.input(|i| (i.pointer.time_since_last_movement(), i.pointer.hover_pos()));
        let video = self.current_ref().is_some_and(|s| s.media_type == MediaType::Video) && self.video.is_some();
        let status = self.video.as_ref().filter(|_| video).map(|p| p.status());
        let over = pointer.is_some_and(|p| self.player_rect.expand(theme::S3).contains(p));
        let show = over || self.drawer_forced || idle < CHROME_SECS || status.as_ref().is_some_and(|s| s.paused) || egui::Popup::is_any_open(ctx);
        if idle < CHROME_SECS {
            // A timed repaint brings one frame only, and this is the frame that hides the bar.
            ctx.request_repaint_after_secs(CHROME_SECS - idle + 0.02);
        }
        if !show && !self.drawer_open && pointer.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        let k = ctx.animate_bool_with_time(egui::Id::new("player"), show && self.show_controls, theme::smooth());
        if k == 0.0 {
            self.player_rect = egui::Rect::NOTHING;
            return;
        }
        let (left, right) = (area.left(), area.right() - if self.show_tags { DRAWER_SPACE } else { 0.0 });
        let room = right - left - 2.0 * theme::S4;
        let center = (left + right) / 2.0;
        let (mut pause, mut seek, mut audio) = (None, None, false);
        let (mut volume, mut muted) = (self.number("videoVolume"), self.flag("videoMuted"));
        // Each part floats on its own, centred. The buttons are at the bottom and the same width always, so that nothing
        // above them can move them: the thumbnails next, and a video's controls last, as they come and go.
        let float = |name: &str, y: f32| egui::Area::new(egui::Id::new(("player", name))).order(egui::Order::Middle).pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(egui::pos2(center, y)).interactable(k > 0.5);
        let mut y = area.bottom() - theme::S4 + (1.0 - k) * theme::S3;
        let t = tok(ctx);
        let margin = egui::Margin::same(8);
        let buttons = float("buttons", y).show(ctx, |ui| {
            ui.set_opacity(k);
            glass::card(ui, glass::bar(ctx), margin, |ui| {
                ui.horizontal(|ui| {
                    if theme::icon_button(ui, icon::PREVIOUS, "Previous", false).clicked() {
                        self.move_by(-1);
                    }
                    if theme::icon_button(ui, if self.playing { icon::PAUSE } else { icon::PLAY }, if self.playing { "Pause the slideshow" } else { "Play the slideshow" }, self.playing).clicked() {
                        self.playing = !self.playing;
                    }
                    if theme::icon_button(ui, icon::NEXT, "Next", false).clicked() {
                        self.move_by(1);
                    }
                    let faved = self.current_ref().is_some_and(|s| self.fav.contains(s));
                    let armed = self.current_ref().is_some_and(|s| self.unfave_armed(s));
                    if let Some((_, at)) = self.unfave.as_ref().filter(|_| armed) {
                        // Back to the plain heart when the wait is over.
                        ui.ctx().request_repaint_after(UNFAVE_WAIT.saturating_sub(at.elapsed()));
                    }
                    let tip = if armed { "Press again to remove it" } else if faved { "Remove from the favorites" } else { "Add to the favorites" };
                    if theme::heart_button(ui, faved, tip, armed).clicked() {
                        self.toggle_favorite();
                    }
                    let len = self.list().len();
                    let counter = if len == 0 { "0 / 0".to_string() } else { format!("{} / {}{}", self.idx() + 1, len, if self.search.as_ref().is_some_and(|s| s.has_more()) && self.mode == Mode::Slideshow { "+" } else { "" }) };
                    let what = if self.mode == Mode::Favorites { "Favorites".to_string() } else if self.reading_list { "Reading list".to_string() } else { self.search.as_ref().map_or(String::new(), |s| s.text.clone()) };
                    // In places of their own: more digits don't change the width.
                    ui.add_sized([84.0, 28.0], egui::Label::new(RichText::new(counter).font(theme::medium(12.5))).truncate()).on_hover_text(what);
                    let mut secs = self.number("secondsPerSlide");
                    if ui.add_sized([58.0, 28.0], egui::DragValue::new(&mut secs).range(1.0..=600.0).suffix(" s")).on_hover_text("Seconds per slide").changed() {
                        self.set("secondsPerSlide", json!(secs));
                    }
                });
            });
        });
        let mut covers = buttons.response.rect;
        y -= buttons.response.rect.height() + theme::S2;
        if self.flag("showThumbs") {
            let height = self.number("thumbHeight") as f32;
            let width = (7.0 * (height * 4.0 / 3.0 + theme::S2) - theme::S2).min(room - 16.0);
            let thumbs = float("thumbnails", y).show(ctx, |ui| {
                ui.set_opacity(k);
                glass::card(ui, glass::bar(ctx), margin, |ui| {
                    ui.set_width(width);
                    self.thumb_strip(ui);
                });
            });
            covers = covers.union(thumbs.response.rect);
            y -= thumbs.response.rect.height() + theme::S2;
        }
        if let Some(status) = &status {
            let video_bar = float("video", y).show(ctx, |ui| {
                ui.set_opacity(k);
                glass::card(ui, glass::bar(ctx), margin, |ui| {
                    ui.set_width(room.min(460.0) - 16.0);
                    ui.horizontal(|ui| {
                        if theme::icon_button(ui, if status.paused { icon::PLAY } else { icon::PAUSE }, if status.paused { "Play the video" } else { "Pause the video" }, false).clicked() {
                            pause = Some(!status.paused);
                        }
                        let speed = if self.video_speed != 1.0 && self.flag("betaVideoKeys") { format!("  {}×", self.video_speed) } else { String::new() };
                        ui.label(RichText::new(format!("{} / {}{speed}", clock(status.position), clock(status.duration))).small().color(t.text2));
                        // Volume at the right end, and the seek bar takes the width between (a slider is slider_width wide).
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().slider_width = 70.0;
                            if ui.add(egui::Slider::new(&mut volume, 0.0..=1.0).show_value(false)).changed() {
                                audio = true;
                            }
                            if theme::icon_button(ui, if muted { icon::MUTED } else { icon::VOLUME }, if muted { "Sound on" } else { "Mute" }, false).clicked() {
                                muted = !muted;
                                audio = true;
                            }
                            ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(30.0);
                            let mut at = status.position;
                            if ui.add(egui::Slider::new(&mut at, 0.0..=status.duration.max(0.1)).show_value(false).trailing_fill(true)).changed() {
                                seek = Some(at);
                            }
                        });
                    });
                });
            });
            covers = covers.union(video_bar.response.rect);
        }
        self.player_rect = covers;
        if let Some(player) = &self.video {
            if let Some(p) = pause {
                player.set_paused(p);
            }
            if let Some(t) = seek {
                player.seek(t);
            }
            if audio {
                player.set_volume(volume, muted);
                self.set("videoVolume", json!(volume));
                self.set("videoMuted", json!(muted));
                if !muted {
                    (self.sound_cut, self.alert) = (false, None);
                }
            }
        }
    }

    /// Everything else of the slideshow, on glass that slides in from the right edge of the window when the pointer
    /// goes there or two fingers swipe to the left, and over the picture. Tags (the button or its hotkey) pin it, and
    /// the picture then makes room.
    fn drawer(&mut self, ctx: &egui::Context) {
        let area = ctx.content_rect();
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let at_edge = pointer.is_some_and(|p| p.x >= area.right() - DRAWER_EDGE);
        let on_it = self.drawer_open && pointer.is_some_and(|p| p.x >= area.right() - DRAWER_SPACE - theme::S4);
        let held = self.drawer_open && (egui::Popup::is_any_open(ctx) || ctx.egui_wants_keyboard_input() || self.search_list_open());
        self.drawer_open = self.show_tags || self.drawer_forced || self.drawer_swiped || at_edge || on_it || held;
        let k = ctx.animate_bool_with_time(egui::Id::new("drawer"), self.drawer_open, theme::drawer_slide());
        let t = tok(ctx);
        if k < 1.0 && self.show_controls && self.player_rect.is_positive() {
            // Where it is: a short mark at the edge, with the player.
            let mark = egui::Rect::from_center_size(egui::pos2(area.right() - 4.0, area.center().y), Vec2::new(3.0, 44.0));
            ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("drawer mark"))).rect_filled(mark, 2, t.hover);
        }
        if k == 0.0 {
            return;
        }
        // Held by its right edge, so that a row too wide grows it into the window rather than out of it.
        let x = egui::lerp(area.right() + theme::S4 + DRAWER_W..=area.right() - RAIL_MARGIN, k);
        let height = area.height() - 2.0 * RAIL_MARGIN;
        egui::Area::new(egui::Id::new("drawer area")).order(egui::Order::Middle).pivot(egui::Align2::RIGHT_TOP).fixed_pos(egui::pos2(x, area.top() + RAIL_MARGIN)).constrain(false).show(ctx, |ui| {
            glass::card(ui, glass::bar(ctx), egui::Margin::same(12), |ui| {
                // Also at most this wide: the rows wrap instead of running off the window's edge.
                ui.set_width(DRAWER_W - 24.0);
                ui.set_max_width(DRAWER_W - 24.0);
                ui.set_height(height - 24.0);
                self.drawer_content(ui);
            });
        });
    }

    fn drawer_content(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let t = tok(&ctx);
        // The search of what is showing, or the filter of the favorites.
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if self.mode == Mode::Slideshow { self.search_field(ui) } else { self.favorites_field(ui) });
        });
        ui.horizontal_wrapped(|ui| {
            if self.mode == Mode::Slideshow {
                self.sites_menu(ui);
                self.search_extras(ui);
            } else {
                self.favorites_extras(ui);
            }
        });
        ui.add_space(theme::S1);
        ui.separator();
        // What can be done with the slide.
        ui.horizontal(|ui| {
            if self.flag("showDownloadButton") && theme::icon_button(ui, icon::DOWNLOAD, "Download", false).clicked() {
                self.download_current();
            }
            if theme::icon_button(ui, icon::POST, "Open the post in the browser", false).clicked() {
                self.open_source();
            }
            if self.flag("betaFileActions") {
                if theme::icon_button(ui, icon::LINK, "Copy the post's link", false).clicked() {
                    self.copy_link(&ui.ctx().clone());
                }
                if theme::icon_button(ui, icon::FOLDER, "Show the file in its folder", false).clicked() {
                    self.show_in_folder();
                }
            }
            if self.flag("betaShuffle") && theme::icon_button(ui, icon::SHUFFLE, "Shuffle the rest of the list", false).clicked() {
                self.shuffle();
            }
            if self.flag("betaWallpaper") && theme::icon_button(ui, icon::WALLPAPER, "Make it the desktop's wallpaper", false).clicked() {
                self.set_wallpaper();
            }
            // Beta (84): voting on e621.
            if self.flag("betaE621Votes") && self.current_ref().is_some_and(|s| s.site_id == "E621") {
                if theme::icon_button(ui, icon::THUMBS_UP, "Vote up on e621 (again: take it back)", false).clicked() {
                    self.vote(1);
                }
                if theme::icon_button(ui, icon::THUMBS_DOWN, "Vote down on e621 (again: take it back)", false).clicked() {
                    self.vote(-1);
                }
            }
            // Beta (90): the pool being read, as one file.
            if let Some(id) = self.pool_being_read().filter(|_| self.flag("betaPoolCbz")) {
                if theme::icon_button(ui, icon::BOOK_DOWN, "Save the whole pool as one CBZ file, which comic readers open", false).clicked() {
                    self.save_pool_cbz(id);
                }
            }
            if theme::icon_button(ui, icon::TAGS, "Keep this panel open beside the picture", self.show_tags).clicked() {
                self.show_tags = !self.show_tags;
                self.set("showTags", json!(self.show_tags));
            }
            let thumbs = self.flag("showThumbs");
            if theme::icon_button(ui, icon::THUMBS, "Thumbnails of the next slides", thumbs).clicked() {
                self.set("showThumbs", json!(!thumbs));
            }
            if self.flag("betaFitModes") {
                let now = self.text("fitMode");
                let name = FIT_MODES.iter().find(|m| m.0 == now).map_or(FIT_MODES[0].1, |m| m.1);
                if theme::icon_button(ui, icon::FIT, &format!("Fit: {name} (click for the next)"), true).clicked() {
                    self.next_fit_mode();
                }
            } else {
                let fit = self.flag("autoFitSlide");
                if theme::icon_button(ui, icon::FIT, "Fit the picture to the window", fit).clicked() {
                    self.set("autoFitSlide", json!(!fit));
                }
            }
        });
        if !self.progress.is_empty() {
            ui.label(RichText::new(&self.progress).small().color(t.text2));
        }
        ui.separator();
        // The tags take the height the pages leave.
        const PAGES: f32 = 5.0 * 36.0 + 12.0;
        if let Some(slide) = self.current() {
            let room = Vec2::new(ui.available_width(), (ui.available_height() - PAGES).max(0.0));
            ui.allocate_ui(room, |ui| {
                ui.set_min_height(room.y);
                self.tags_panel(ui, &slide);
            });
        }
        ui.separator();
        let (mosaic_ok, favorites) = (!self.list().is_empty(), self.mode == Mode::Favorites);
        for (glyph, label, action, on, enabled) in [
            (icon::HOME, "Home", "home", false, true),
            (icon::MOSAIC, "Mosaic", "", false, mosaic_ok),
            (icon::POOLS, "Pools", "openPools", false, true),
            (icon::HEART, "Favorites", "openFavorites", favorites, true),
            (icon::SETTINGS, "Settings", "openSettings", false, true),
        ] {
            if ui.add_enabled_ui(enabled, |ui| theme::drawer_row(ui, glyph, label, on)).inner.clicked() {
                if action.is_empty() {
                    self.show_mosaic = true;
                    self.mosaic_seek = true;
                } else {
                    self.act(&ctx, action);
                }
            }
        }
    }

    /// The post's own links: its pools and family (searches) and where the artist posted it (the browser).
    fn post_links(&self, slide: &Slide) -> Vec<(char, String, String, bool)> {
        let saved = self.store.get("savedPools").and_then(|p| p.as_array().cloned()).unwrap_or_default();
        let mut links: Vec<(char, String, String, bool)> = slide
            .pools
            .iter()
            .map(|id| {
                let name = saved.iter().find(|p| p["id"].as_u64() == Some(*id)).and_then(|p| p["name"].as_str()).map(|n| n.replace('_', " "));
                (icon::POOLS, name.unwrap_or_else(|| format!("Pool #{id}")), format!("pool:{id}"), true)
            })
            .collect();
        if let Some(search) = slide.family_search() {
            let label = if slide.parent.is_some() { "Parent and siblings" } else { "Children" };
            links.push((icon::MOSAIC, label.into(), search, true));
        }
        if self.flag("betaSimilar") && slide.site_id == "E621" {
            links.push((icon::MOSAIC, "Similar posts".into(), SIMILAR.into(), true));
        }
        if let Some(name) = super::settings_ui::artist_of(slide).filter(|_| self.flag("betaArtistPage")) {
            links.push((icon::PALETTE, format!("Artist: {}", name.replace('_', " ")), format!("{ARTIST}{name}"), true));
        }
        for url in &slide.sources {
            let host = super::net::web_url(url).and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()));
            links.push((icon::SITES, host.unwrap_or_else(|| url.clone()), url.clone(), false));
        }
        links
    }

    fn tags_panel(&mut self, ui: &mut egui::Ui, slide: &Slide) {
        let mut clicked: Option<String> = None;
        let links = self.post_links(slide);
        let mut link: Option<(String, bool)> = None;
        let collections = if self.flag("betaCollections") { Some(self.collections()) } else { None };
        let (mut toggled, mut added) = (None, false);
        // Beta (83): the user's e621 sets, those this post is in lit; asked for once, and once a post.
        let post = super::slide::id_text(&slide.id);
        let sets = (self.flag("betaE621Sets") && slide.site_id == "E621" && self.store.string("e621Login").is_some()).then(|| {
            if self.my_sets.is_none() {
                self.my_sets = Some(vec![]);
                session::my_sets(&self.engine, self.tx.clone());
            }
            if !self.post_sets.contains_key(&post) {
                self.post_sets.insert(post.clone(), vec![]);
                session::post_sets(&self.engine, self.tx.clone(), post.clone());
            }
            let has = self.post_sets.get(&post).cloned().unwrap_or_default();
            self.my_sets.clone().unwrap_or_default().into_iter().map(|(id, name)| (id, name, has.contains(&id))).collect::<Vec<_>>()
        });
        let mut set_toggled = None;
        egui::ScrollArea::vertical().id_salt("tags").auto_shrink(false).show(ui, |ui| {
            let t = tok(ui.ctx());
            for (glyph, label, target, search) in &links {
                let row = theme::drawer_row(ui, *glyph, label, false);
                if (if *search { row } else { row.on_hover_text(target) }).clicked() {
                    link = Some((target.clone(), *search));
                }
            }
            if !links.is_empty() {
                ui.add_space(theme::S2);
            }
            // Beta (44): the uploader's description, as the site wrote it (e621's DText marks stay).
            if !slide.description.is_empty() && self.flag("betaDescription") {
                ui.label(RichText::new("DESCRIPTION").font(theme::medium(10.5)).color(t.muted));
                ui.add(egui::Label::new(RichText::new(&slide.description).color(t.text)).wrap());
                ui.add_space(theme::S2);
            }
            // Beta (82): the collections; those this post is in are lit, and a click puts it in or takes it out.
            if let Some(collections) = &collections {
                let key = post_key(slide);
                ui.label(RichText::new("COLLECTIONS").font(theme::medium(10.5)).color(t.muted));
                ui.horizontal_wrapped(|ui| {
                    for (name, posts) in collections {
                        if theme::chip(ui, name, posts.contains(&key)).clicked() {
                            toggled = Some(name.clone());
                        }
                    }
                    let edit = ui.add(egui::TextEdit::singleline(&mut self.collection_box).hint_text("New collection").desired_width(130.0));
                    added = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.collection_box.trim().is_empty();
                });
                ui.add_space(theme::S2);
            }
            if let Some(sets) = sets.as_ref().filter(|s| !s.is_empty()) {
                ui.label(RichText::new("E621 SETS").font(theme::medium(10.5)).color(t.muted));
                ui.horizontal_wrapped(|ui| {
                    for (id, name, has) in sets {
                        if theme::chip(ui, &name.replace('_', " "), *has).on_hover_text(if *has { "In this set: a click takes it out" } else { "A click puts it in this set" }).clicked() {
                            set_toggled = Some((*id, !*has));
                        }
                    }
                });
                ui.add_space(theme::S2);
            }
            let groups = super::slide::tag_groups(slide);
            for (category, tags) in groups {
                if !category.is_empty() {
                    ui.label(RichText::new(category.to_uppercase()).font(theme::medium(10.5)).color(t.muted));
                }
                for tag in tags {
                    let text = RichText::new(tag.replace('_', " ")).color(category_color(&category, t));
                    if ui.add(egui::Label::new(text).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        clicked = Some(tag);
                    }
                }
                ui.add_space(theme::S2);
            }
        });
        if let Some(tag) = clicked {
            self.toggle_tag_search(&tag);
        }
        if let Some(name) = toggled {
            self.toggle_in_collection(&name, slide);
        }
        if let Some((set, add)) = set_toggled {
            self.toggle_in_set(set, post, add);
        }
        // A new collection, with this post in it.
        if added {
            let name = std::mem::take(&mut self.collection_box).trim().to_string();
            self.new_collection(&name);
            self.toggle_in_collection(&name, slide);
        }
        match link {
            Some((search, true)) if search == SIMILAR => session::similar(&self.engine, self.tx.clone(), slide.id.as_u64().unwrap_or_default()),
            Some((search, true)) if search.starts_with(ARTIST) => {
                if let Some(site) = Site::from_id(&slide.site_id) {
                    self.open_artist(&search[ARTIST.len()..], site);
                }
            }
            Some((search, true)) => self.start_search_on(&search, Site::from_id(&slide.site_id)),
            Some((url, false)) if super::net::web_url(&url).is_some() => {
                let _ = open::that(&url);
            }
            _ => {}
        }
    }

    /// One picture (or a still of one) in `rect`, if it is at hand.
    fn draw_picture(&mut self, ui: &egui::Ui, rect: egui::Rect, url: &str, alpha: f32, elapsed: Duration) {
        if let Some(State::Ready(picture)) = self.media.get(url) {
            media::paint(ui, rect, &picture.frame_at(elapsed).texture, picture.size, alpha, 0.0);
            if let Some(after) = picture.next_frame_in(elapsed) {
                ui.ctx().request_repaint_after(after);
            }
        }
    }

    /// How many times its own size a picture of `size` is shown in `area`: by the fit mode (beta 38), else fitted or
    /// at its own size.
    fn picture_scale(&self, area: Vec2, size: Vec2) -> f32 {
        let (wide, tall) = (area.x / size.x, area.y / size.y);
        if !self.flag("betaFitModes") {
            return if self.flag("autoFitSlide") { wide.min(tall) } else { 1.0 };
        }
        match self.text("fitMode").as_str() {
            "fill" => wide.max(tall),
            "width" => wide,
            "height" => tall,
            "own" => 1.0,
            "smaller" => wide.min(tall).min(1.0),
            _ => wide.min(tall),
        }
    }

    /// Beta (38): the next way to fit the picture, and its name for a moment.
    fn next_fit_mode(&mut self) {
        let now = self.text("fitMode");
        let n = FIT_MODES.iter().position(|m| m.0 == now).map_or(1, |n| (n + 1) % FIT_MODES.len());
        self.set("fitMode", json!(FIT_MODES[n].0));
        self.notices.retain(|(t, _)| !t.starts_with("Fit: "));
        self.notice(format!("Fit: {}", FIT_MODES[n].1));
    }

    /// Beta (43): the post's notes as boxes over the picture (asked for the first time it is shown); the pointer over
    /// one shows what it says.
    fn draw_notes(&mut self, ui: &mut egui::Ui, slide: &Slide, place: egui::Rect) {
        if !matches!(slide.site_id.as_str(), "E621" | "DANB") || slide.width <= 0 || slide.height <= 0 {
            return;
        }
        let key = slide.key();
        let Some(notes) = self.notes.get(&key) else {
            self.notes.insert(key, vec![]);
            return session::notes(&self.engine, self.tx.clone(), slide);
        };
        let scale = Vec2::new(place.width() / slide.width as f32, place.height() / slide.height as f32);
        for (n, note) in notes.iter().enumerate() {
            let [x, y, w, h] = note.rect;
            let at = egui::Rect::from_min_size(place.min + Vec2::new(x, y) * scale, Vec2::new(w, h) * scale);
            let response = ui.interact(at, egui::Id::new(("note", n)), Sense::hover());
            let fill = Color32::from_rgba_unmultiplied(255, 250, 220, if response.hovered() { 70 } else { 28 });
            ui.painter().rect(at, 2.0, fill, egui::Stroke::new(1.0, Color32::from_black_alpha(140)), egui::StrokeKind::Inside);
            response.on_hover_text(&note.text);
        }
    }

    /// A picture in `place` with `alpha`, cut to `clip` (a change of slide).
    fn draw_clipped(&mut self, ui: &mut egui::Ui, (place, alpha, clip): (egui::Rect, f32, egui::Rect), url: &str, elapsed: Duration) {
        let mut cut = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
        cut.set_clip_rect(clip.intersect(ui.clip_rect()));
        self.draw_picture(&cut, place, url, alpha, elapsed);
    }

    /// Beta (92): a pool's pages are turned like paper, and dragged across to turn them.
    fn page_turns(&self) -> bool {
        self.flag("betaPageTurn") && self.pool_being_read().is_some()
    }

    /// Beta (92): the old page lies over the new one and folds away from its outer edge (the right going forward,
    /// the left going back), its back a pale flap and its shadow on the page below.
    fn draw_turn(&mut self, ui: &mut egui::Ui, k: f32, (was, was_rect): (&str, egui::Rect), (now, place): (&str, egui::Rect), area: egui::Rect, elapsed: Duration) {
        let e = k * k * (3.0 - 2.0 * k);
        self.draw_picture(ui, place, now, 1.0, elapsed);
        let (near, far) = if self.on_screen.forward { (was_rect.left(), was_rect.right()) } else { (was_rect.right(), was_rect.left()) };
        let (fold, flap) = page_fold(near, far, e);
        let band = egui::Rect::from_x_y_ranges(near.min(fold)..=near.max(fold), was_rect.y_range()).intersect(area);
        self.draw_clipped(ui, (was_rect, 1.0, band), was, elapsed);
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let rows = was_rect.intersect(area);
        let out = if far > near { 1.0 } else { -1.0 };
        shade(&painter, rows, (fold, Color32::from_black_alpha((120.0 * (1.0 - e)) as u8)), (fold + out * 36.0, Color32::TRANSPARENT));
        if (fold - flap).abs() > 0.5 {
            shade(&painter, rows, (fold, Color32::from_gray(250)), (flap, Color32::from_gray(196)));
            shade(&painter, rows, (flap, Color32::from_black_alpha(70)), (flap - out * 14.0, Color32::TRANSPARENT));
        }
    }

    /// Beta (32): the transition chosen in Settings › Beta, else (and for a style no longer offered) the fade.
    fn transition_style(&self) -> &'static str {
        if self.page_turns() {
            "turn"
        } else if self.flag("betaTransitions") && self.text("transition") == "slide" {
            "slide"
        } else {
            "fade"
        }
    }

    /// Beta (41): a pool read in a wide window shows two upright pages side by side like an open book, this one on
    /// the left and the next on the right, meeting in the middle. Only when both pictures are here, and not zoomed.
    fn draw_spread(&mut self, ui: &egui::Ui, rect: egui::Rect, slide: &Slide) -> bool {
        self.spread = false;
        if !self.flag("betaSpread") || self.pool_being_read().is_none() || rect.width() <= rect.height() || self.zoom.z > 1.0 {
            return false;
        }
        let Some(next) = self.list().get(self.idx() + 1).cloned() else { return false };
        let upright = |app: &mut Self, s: &Slide| -> Option<Vec2> {
            let url = app.shown_url(s);
            let Some(State::Ready(p)) = app.media.get(&url).filter(|_| s.media_type != MediaType::Video) else { return None };
            let size = Vec2::new(p.size[0] as f32, p.size[1] as f32);
            // A long strip (beta 39) would be a sliver: it goes down the screen on its own.
            (size.y > size.x && size.y < size.x * 2.5).then_some(size)
        };
        let (Some(left), Some(right)) = (upright(self, slide), upright(self, &next)) else { return false };
        self.spread = true;
        self.on_screen = OnScreen::default();
        let spine = rect.center().x;
        let page = |size: Vec2, left_side: bool| {
            let size = size * (rect.width() / 2.0 / size.x).min(rect.height() / size.y);
            let x = if left_side { spine - size.x } else { spine };
            egui::Rect::from_min_size(egui::pos2(x, rect.center().y - size.y / 2.0), size)
        };
        let elapsed = self.shown_at.map(|t| t.elapsed()).unwrap_or_default();
        let bare = self.bare();
        for (s, size, left_side) in [(slide, left, true), (&next, right, false)] {
            let place = page(size, left_side);
            self.draw_picture(ui, place, &self.shown_url(s), 1.0, elapsed);
            if self.fav.contains(s) && !bare {
                fave_mark(ui, place);
            }
        }
        true
    }

    fn viewer(&mut self, ui: &mut egui::Ui) {
        self.spread = false;
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let Some(slide) = self.current() else {
            self.on_screen = OnScreen::default();
            self.front_page(ui, rect);
            return;
        };
        if self.zoom.url != self.shown_url(&slide) {
            self.zoom = Zoom::new(self.shown_url(&slide));
        }
        if !self.zoomed() {
            self.wheel_slides(ui, &response);
        }
        if self.roll.moving() {
            // No fade when it stops: the strip has already brought the picture in.
            self.on_screen = OnScreen::default();
            self.strip(ui, rect);
            return;
        }
        let t = tok(ui.ctx());
        let url = self.shown_url(&slide);
        let faved = self.fav.contains(&slide) && !self.bare();
        if slide.media_type == MediaType::Video && self.flag("betaPuryfi") {
            self.on_screen = OnScreen::default();
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Videos aren't shown while PuryFi censors.", egui::FontId::proportional(16.0), t.text2);
            return;
        }
        if slide.media_type == MediaType::Video {
            self.on_screen = OnScreen::default();
            let place = self.video_view(ui, rect, &response);
            if faved {
                fave_mark(ui, place);
            }
            return;
        }
        // Beta (92): a page dragged across turns, right to left to the next one.
        if self.page_turns() && self.zoom.z <= 1.0 && response.drag_stopped() {
            let dx = ui.input(|i| i.pointer.press_origin().zip(i.pointer.latest_pos()).map(|(a, b)| b.x - a.x)).unwrap_or(0.0);
            if dx.abs() > rect.width() * 0.08 {
                self.move_by(if dx < 0.0 { 1 } else { -1 });
            }
        }
        if self.draw_spread(ui, rect, &slide) {
            if response.secondary_clicked() {
                self.copy_picture(&slide);
            }
            return;
        }
        let elapsed = self.shown_at.map(|t| t.elapsed()).unwrap_or_default();
        let thumb = media::thumb(&self.copies_or(&slide.preview_file_url));
        // The picture, or until it has come the thumbnail, which is usually here already.
        let (mut showing, mut place) = (String::new(), egui::Rect::NOTHING);
        match self.media.get(&url) {
            Some(State::Ready(picture)) => {
                let size = Vec2::new(picture.size[0] as f32, picture.size[1] as f32);
                let long = self.long_picture(&slide, &url).is_some();
                let scale = if long { rect.width() / size.x } else { self.picture_scale(rect.size(), size) };
                showing = url.clone();
                place = self.zoom_place(ui, &response, rect, size * scale, scale);
                // How far through its time the slide is, by its own clock (which stands while paused).
                let t = (self.slide_clock().unwrap_or_default().as_secs_f64() / self.slide_seconds(&slide, &url)).min(1.0) as f32;
                let moving = t < 1.0 && self.playing;
                if long && self.zoom.z <= 1.0 {
                    // Beta (39): a long picture is gone down from the top while it is shown.
                    let below = (place.height() - rect.height()).max(0.0);
                    place = place.translate(Vec2::new(0.0, rect.top() - place.top() - below * t));
                    if moving {
                        ui.ctx().request_repaint();
                    }
                } else if self.flag("betaKenBurns") && self.zoom.z <= 1.0 {
                    // Beta (33): it moves slowly over the slide's time while the slideshow plays, unless it is
                    // zoomed in by hand; paused, it eases back to the picture as it is.
                    use std::hash::{Hash, Hasher};
                    let mut seed = std::collections::hash_map::DefaultHasher::new();
                    slide.key().hash(&mut seed);
                    let on = ui.ctx().animate_bool_with_time(egui::Id::new("ken burns"), self.playing, theme::smooth() * 2.0);
                    place = place.lerp_towards(&ken_burns(place, &self.text("kenBurns"), t, seed.finish()), on);
                    if moving {
                        ui.ctx().request_repaint();
                    }
                }
            }
            Some(State::Failed(e)) => {
                let text = format!("Couldn't load the picture ({})", e.trim());
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(16.0), t.text2);
            }
            _ => {
                if let Some(State::Ready(p)) = self.media.get(&thumb) {
                    let (w, h) = (p.size[0] as f32, p.size[1] as f32);
                    let scale = (rect.width() / w).min(rect.height() / h);
                    showing = thumb.clone();
                    place = egui::Rect::from_center_size(rect.center(), Vec2::new(w * scale, h * scale));
                }
                ui.put(egui::Rect::from_center_size(rect.center(), Vec2::splat(36.0)), egui::Spinner::new().size(36.0).color(t.accent));
            }
        }
        if showing.is_empty() {
            self.on_screen = OnScreen::default();
            return;
        }
        if showing != self.on_screen.url {
            let was = std::mem::take(&mut self.on_screen);
            // Beta (32): the way it comes in; its own thumbnail giving way to it only fades.
            let style = if was.post == slide.key() { "fade" } else { self.transition_style() };
            self.on_screen = OnScreen { url: showing.clone(), was: was.url, was_rect: was.rect, rect: place, at: Some(Instant::now()), post: slide.key(), style, forward: self.step >= 0 };
        }
        self.on_screen.rect = place;
        // Beta (32): snappy, about a fifth of a second with the Fast animations.
        let length = theme::smooth() * if self.on_screen.style == "turn" { 3.0 } else if self.flag("betaTransitions") { 2.0 } else { 1.0 };
        let k = match (self.on_screen.at, length > 0.0 && !self.on_screen.was.is_empty()) {
            (Some(at), true) => (at.elapsed().as_secs_f32() / length).min(1.0),
            _ => 1.0,
        };
        if k < 1.0 {
            ui.ctx().request_repaint();
            let (was, was_rect) = (self.on_screen.was.clone(), self.on_screen.was_rect);
            if self.on_screen.style == "turn" {
                self.draw_turn(ui, k, (&was, was_rect), (&showing, place), rect, elapsed);
            } else {
                let [old, new] = transition(self.on_screen.style, k, self.on_screen.forward, was_rect, place, rect);
                self.draw_clipped(ui, old, &was, elapsed);
                self.draw_clipped(ui, new, &showing, elapsed);
            }
        } else {
            self.draw_picture(ui, place, &showing, 1.0, elapsed);
            if self.flag("betaNotes") && !self.bare() {
                self.draw_notes(ui, &slide, place);
            }
        }
        if faved {
            fave_mark(ui, place);
        }
        if response.middle_clicked() {
            self.open_source();
        }
        if response.secondary_clicked() {
            self.copy_picture(&slide);
        }
    }

    /// Where the picture goes, `shown` big as it is usually, `scale` times its own size. Pinch or Ctrl+wheel
    /// zooms around the pointer and a double click goes between that and its own size (twice that if it is
    /// already). A picture bigger than the window is moved by dragging, and when zoomed in also by the wheel.
    fn zoom_place(&mut self, ui: &egui::Ui, response: &egui::Response, rect: egui::Rect, shown: Vec2, scale: f32) -> egui::Rect {
        let most = (8.0 / scale).max(1.0);
        let zoom = &mut self.zoom;
        let zoom_to = |zoom: &mut Zoom, z: f32, at: egui::Pos2| {
            let z = z.clamp(1.0, most);
            // The point under the pointer stays there.
            let centre = at - (at - (rect.center() + zoom.offset)) * (z / zoom.z);
            zoom.offset = centre - rect.center();
            zoom.z = z;
        };
        if let Some(at) = response.hover_pos() {
            let delta = ui.input(|i| i.zoom_delta());
            if delta != 1.0 {
                zoom_to(zoom, zoom.z * delta, at);
            }
            if response.double_clicked() {
                let z = if zoom.z > 1.0 { 1.0 } else if scale < 0.99 { 1.0 / scale } else { 2.0 };
                zoom_to(zoom, z, at);
            }
        }
        if response.dragged() {
            zoom.offset += response.drag_delta();
        }
        if zoom.z > 1.0 && response.hovered() {
            zoom.offset += ui.input(|i| i.smooth_scroll_delta);
        }
        let size = shown * zoom.z;
        let room = ((size - rect.size()) / 2.0).max(Vec2::ZERO);
        zoom.offset = zoom.offset.clamp(-room, room);
        if response.dragged() && room != Vec2::ZERO {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        egui::Rect::from_center_size(rect.center() + zoom.offset, size)
    }

    /// The wheel goes from slide to slide over the picture, unless a hotkey has the wheel. Down is the next one.
    /// With animations on the touchpad moves the slides as a strip (`roll.rs`), and a notch slides one in.
    fn wheel_slides(&mut self, ui: &egui::Ui, response: &egui::Response) {
        let smooth = theme::smooth() > 0.0;
        let page = response.rect.height() + ROLL_GAP;
        let len = self.list().len();
        let room = |i: usize| (len.saturating_sub(i + 1), i);
        if response.hovered() && !self.hotkeys.map.values().flatten().any(|code| hotkeys::is_wheel(*code)) {
            let now = Instant::now();
            let mut lines = 0.0;
            for event in ui.input(|i| i.events.clone()) {
                let egui::Event::MouseWheel { unit, delta, modifiers, .. } = event else { continue };
                // Mostly sideways is the swipe back.
                if modifiers.any() || delta.y == 0.0 || delta.x.abs() > delta.y.abs() {
                    continue;
                }
                // Windows tells a touchpad in fractions of a line and a mouse's notch as a whole one.
                if unit == egui::MouseWheelUnit::Point || delta.y.fract() != 0.0 || self.roll.in_gesture(now) {
                    lines -= if unit == egui::MouseWheelUnit::Point { delta.y / crate::roll::POINTS_PER_LINE } else { delta.y };
                    continue;
                }
                let by = if delta.y < 0.0 { 1 } else { -1 };
                let room = room(self.idx());
                // Past the last one the notch goes round to the start (or waits for more) as before.
                if smooth && (if by > 0 { room.0 } else { room.1 }) > 0 {
                    self.roll.nudge(by, room);
                } else {
                    self.move_by(by);
                }
            }
            if lines != 0.0 {
                if smooth {
                    self.roll.drag(lines, now);
                } else {
                    // Without animations a touchpad steps a slide each time it has gone past the friction.
                    self.wheel += lines;
                    if self.wheel.abs() >= crate::roll::EDGE {
                        self.move_by(self.wheel.signum() as i64);
                        self.wheel = 0.0;
                    }
                }
            }
        }
        if self.roll.moving() {
            let moving = self.roll.step(Instant::now(), page, room(self.idx()));
            loop {
                let by = self.roll.take_page(page, room(self.idx()));
                if by == 0 {
                    break;
                }
                self.move_by(by);
            }
            if moving {
                ui.ctx().request_repaint();
            }
        }
    }

    /// The slides around the current one, one window-height apart, while the strip moves.
    fn strip(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        let page = rect.height() + ROLL_GAP;
        let idx = self.idx() as i64;
        let near: Vec<(i64, Slide)> = (-2..=2i64).filter_map(|o| Some((o, self.list().get(usize::try_from(idx + o).ok()?)?.clone()))).collect();
        for (o, slide) in near {
            let at = rect.translate(Vec2::new(0.0, o as f32 * page - self.roll.y));
            if !at.intersects(rect) {
                continue;
            }
            // The whole picture if it is here, otherwise the thumbnail (always for a video).
            let full = self.shown_url(&slide);
            let thumb = media::thumb(&self.copies_or(&slide.preview_file_url));
            let is_full = slide.media_type != MediaType::Video && matches!(self.media.get(&full), Some(State::Ready(_)));
            let url = if is_full { full } else { thumb };
            let Some(State::Ready(p)) = self.media.get(&url) else { continue };
            let (w, h) = (p.size[0] as f32, p.size[1] as f32);
            let scale = if is_full { self.picture_scale(at.size(), Vec2::new(w, h)) } else { (at.width() / w).min(at.height() / h) };
            self.draw_picture(ui, egui::Rect::from_center_size(at.center(), Vec2::new(w * scale, h * scale)), &url, 1.0, Duration::ZERO);
        }
    }

    /// The video in its own shape, the blurred picture around it. Returns where it is.
    fn video_view(&mut self, ui: &mut egui::Ui, rect: egui::Rect, response: &egui::Response) -> egui::Rect {
        let Some(player) = &self.video else {
            let text = self.video_error.clone().unwrap_or_else(|| "Video playback is not available.".into());
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(16.0), tok(ui.ctx()).text2);
            if response.middle_clicked() {
                self.open_source();
            }
            return rect;
        };
        let place = player.display_size().map_or(rect, |[w, h]| {
            let scale = (rect.width() / w).min(rect.height() / h);
            egui::Rect::from_center_size(rect.center(), Vec2::new(w * scale, h * scale))
        });
        player.paint(ui, place);
        if response.clicked() {
            player.set_paused(!player.status().paused);
        }
        if response.middle_clicked() {
            self.open_source();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        place
    }

    fn front_page(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let t = tok(ui.ctx());
        if self.mode == Mode::Favorites {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "No favorites to show.", egui::FontId::proportional(16.0), t.text2);
            return;
        }
        let searching = self.search.as_ref().is_some_and(|s| s.loading);
        let cards = !searching && self.search.is_none() && self.flag("quickCards") && self.quick_cards(ui, rect);
        if !cards {
            let text = if searching { "Searching…" } else { "Type a search above." };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(18.0), t.text2);
        }
    }

    /// The quick searches in the mosaic's columns: the first picture of the results with the name on glass over it.
    /// After them the search history, newest first, on the sites ticked now, so that the page goes on.
    /// Click runs the search. Says whether there are any.
    fn quick_cards(&mut self, ui: &mut egui::Ui, rect: egui::Rect) -> bool {
        let quick: Vec<Value> = self.store.get("quickSearches").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        // (saved search's number, sites, tags, cover key)
        let mut cards: Vec<(Option<usize>, Vec<Site>, String, String)> = quick
            .iter()
            .enumerate()
            .filter_map(|(n, q)| {
                let sites: Vec<Site> = q["sites"].as_array()?.iter().filter_map(|s| s.as_str().and_then(Site::from_id)).collect();
                (!sites.is_empty()).then(|| (Some(n), sites, q["tags"].as_str().unwrap_or("").to_string(), String::new()))
            })
            .collect();
        let ticked = session::ticked_sites(&self.store);
        if !ticked.is_empty() {
            let history: Vec<Value> = self.store.get("searchHistory").and_then(|v| v.as_array().cloned()).unwrap_or_default();
            for tags in history.iter().rev().filter_map(Value::as_str) {
                if !cards.iter().any(|c| c.2.trim() == tags) {
                    cards.push((None, ticked.clone(), tags.to_string(), String::new()));
                }
            }
        }
        if cards.is_empty() {
            return false;
        }
        for c in &mut cards {
            c.3 = format!("{}|{}", c.1.iter().map(|s| s.id()).collect::<Vec<_>>().join(","), c.2.trim());
        }
        self.first_cover = cards[0].3.clone();
        // A picture is at least this tall for its width, so that the glass plate fits on it.
        let ratios: Vec<f32> = cards.iter().map(|c| self.covers.get(&c.3).filter(|s| s.width > 0 && s.height > 0).map_or(0.8, |s| (s.height as f32 / s.width as f32).max(0.6))).collect();
        self.zoom_mosaic(ui);
        let target = (self.number("readingThumbWidth") as f32).max(260.0);
        let (cells, total, column) = masonry(&ratios, rect.width() - theme::S2, target);
        let big = column * ui.ctx().pixels_per_point() > 200.0;
        let t = tok(ui.ctx());
        let mut run = None;
        let mut ask = Vec::new();
        let offline = self.flag("offlineMode");
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            egui::ScrollArea::vertical().id_salt("saved searches").auto_shrink(false).show_viewport(ui, |ui, viewport| {
                ui.set_height(total);
                let origin = ui.max_rect().min.to_vec2();
                for (i, (n, sites, tags, key)) in cards.iter().enumerate().filter(|(i, _)| cells[*i].intersects(viewport)) {
                    let tile = cells[i].translate(origin);
                    let id = ui.id().with(("saved", key));
                    if !offline && self.covers_asked.insert(key.clone()) {
                        ask.push(i);
                    }
                    let cover = self.covers.get(key).cloned();
                    let url = cover.as_ref().map_or(String::new(), |s| s.sample_file_url.clone().filter(|u| big && !u.is_empty()).unwrap_or_else(|| s.preview_file_url.clone()));
                    let title = if tags.is_empty() { "(what is in the box)".to_string() } else { tags.clone() };
                    if self.tile(ui, tile, id, &url).on_hover_text(&title).clicked() {
                        run = Some(i);
                    }
                    if let Some(n) = n {
                        theme::badge(ui, egui::Rect::from_min_size(tile.min + Vec2::splat(6.0), Vec2::splat(24.0)), ((n + 1) % 10).to_string(), theme::medium(12.5), Color32::WHITE);
                    }
                    let plate = egui::Rect::from_min_max(egui::pos2(tile.left() + 6.0, tile.bottom() - 66.0), tile.right_bottom() - Vec2::splat(6.0));
                    ui.painter().add(glass::frost(ui.ctx(), plate, glass::Look { radius: theme::RADIUS_M as f32, tint: t.glass, passes: 3 }, 1.0));
                    let names: Vec<&str> = sites.iter().map(|s| s.name()).collect();
                    let main_tags = cover.and_then(|s| s.tag_groups).map_or(String::new(), |groups| {
                        ["artist", "character", "copyright"].iter().filter_map(|c| groups.get(*c)?.as_array()).flatten().filter_map(Value::as_str).take(3).collect::<Vec<_>>().join(" ").replace('_', " ")
                    });
                    // One row each, cut with … at the plate's edge.
                    let line = |text: String, y: f32, font: egui::FontId, color: Color32| {
                        let mut job = egui::text::LayoutJob::simple(text, font, color, plate.width() - 20.0);
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        ui.painter().galley(egui::pos2(plate.left() + 10.0, plate.top() + y), ui.painter().layout_job(job), color);
                    };
                    line(title, 7.0, theme::semibold(14.0), t.text);
                    line(names.join(", "), 27.0, egui::FontId::proportional(11.5), t.text2);
                    line(main_tags, 42.0, egui::FontId::proportional(11.5), t.muted);
                }
            });
        });
        for i in ask {
            let (engine, tx, sites, tags, key) = (self.engine.clone(), self.tx.clone(), cards[i].1.clone(), cards[i].2.clone(), cards[i].3.clone());
            self.engine.rt.spawn(async move {
                if let Some(slide) = session::first_slide(&engine, sites, &tags).await {
                    let _ = tx.send(Msg::Cover { key, slide: Box::new(slide) });
                    engine.wake();
                }
            });
        }
        match run.map(|i| &cards[i]) {
            Some((Some(n), ..)) => self.run_quick_search(*n),
            Some((None, _, tags, _)) => self.start_search(&tags.clone()),
            None => {}
        }
        true
    }

    /// A new screen comes up out of a short dimming.
    fn page_fade(&mut self, ctx: &egui::Context) {
        let Some(at) = self.changed_at else { return };
        let k = if theme::smooth() > 0.0 { at.elapsed().as_secs_f32() / theme::smooth() } else { 1.0 };
        if k >= 1.0 {
            self.changed_at = None;
            return;
        }
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("page fade"))).rect_filled(ctx.content_rect(), 0.0, tok(ctx).base.gamma_multiply(0.5 * (1.0 - k)));
        ctx.request_repaint();
    }

    /// Two fingers to the right pull the page with them; lifting them goes back, or the page springs home.
    fn swipe_back(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let width = ctx.content_rect().width();
        let mut dx = 0.0;
        let mut any = false;
        // A zoomed-in picture takes the fingers itself.
        let zoomed = self.zoomed();
        for event in ctx.input(|i| i.events.clone()) {
            let egui::Event::MouseWheel { unit, delta, modifiers, .. } = event else { continue };
            // Scrolling down a page with a little sideways in it is not a swipe.
            if modifiers.any() || delta.x == 0.0 || (self.swipe.x == 0.0 && (zoomed || delta.x.abs() < delta.y.abs())) {
                continue;
            }
            any = true;
            dx += delta.x
                * match unit {
                    egui::MouseWheelUnit::Line => SWIPE_POINTS_PER_LINE,
                    egui::MouseWheelUnit::Point => 1.0,
                    egui::MouseWheelUnit::Page => width,
                };
        }
        let prev = self.swipe.last;
        let new_gesture = prev.is_none_or(|t| now - t > SWIPE_GAP);
        if any {
            self.swipe.last = Some(now);
        }
        if let Some((at, from, back)) = self.swipe.out {
            let k = if theme::smooth() > 0.0 { (at.elapsed().as_secs_f32() / 0.22).min(1.0) } else { 1.0 };
            let to = if back { width } else { 0.0 };
            self.swipe.x = from + (to - from) * (1.0 - (1.0 - k).powi(3));
            if k < 1.0 {
                ctx.request_repaint();
                return;
            }
            self.swipe.out = None;
            self.swipe.x = 0.0;
            // With its picture already under it, the page comes without a fade.
            let pictured = self.back.last().is_some_and(|(s, _)| self.swipe.snaps.iter().any(|(k, _)| k == s));
            if back && self.go_back() {
                if pictured {
                    self.swipe.handoff = Some(now);
                } else {
                    self.changed_at = Some(now);
                }
            }
            return;
        }
        // The touchpad coasts on after the fingers lift; that and a swipe that started wrong are let go by.
        if self.swipe.spent {
            if !new_gesture {
                return;
            }
            self.swipe.spent = false;
        }
        // In the slideshow two fingers to the left bring the drawer out, and the back swipe puts it away first.
        let slideshow = !self.covered() && self.current_ref().is_some();
        self.drawer_swiped &= slideshow;
        if any && self.swipe.x == 0.0 && slideshow && ((dx < 0.0 && !self.drawer_swiped) || (dx > 0.0 && self.drawer_swiped)) {
            self.drawer_swiped = dx < 0.0;
            self.swipe.spent = true;
            return;
        }
        if any && self.swipe.x == 0.0 {
            let over_thumbs = slideshow && ctx.pointer_hover_pos().is_some_and(|p| self.player_rect.contains(p));
            if dx <= 0.0 || over_thumbs || self.back.is_empty() {
                self.swipe.spent = true;
                return;
            }
        }
        if any {
            let dt = prev.filter(|_| !new_gesture).map_or(1.0 / 60.0, |t| (now - t).as_secs_f32().max(0.004));
            self.swipe.speed = if new_gesture { dx / dt } else { 0.6 * self.swipe.speed + 0.4 * dx / dt };
            self.swipe.x = (self.swipe.x + dx).clamp(0.0, width);
        }
        if self.swipe.x > 0.0 {
            if self.swipe.last.is_some_and(|t| now - t > SWIPE_GAP) {
                let back = self.swipe.x > width * 0.3 || (self.swipe.speed > 800.0 && self.swipe.x > 40.0);
                self.swipe.out = Some((now, self.swipe.x, back));
                self.swipe.spent = true;
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(SWIPE_GAP);
            }
        }
    }

    /// Keeps a picture of the screen for the swipe back: when it has settled after arriving, every 2 s while its
    /// pictures may still be loading, and after the user stops scrolling, clicking or typing on it.
    fn snapshot(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        for event in ctx.input(|i| i.events.clone()) {
            let egui::Event::Screenshot { image, user_data, .. } = event else { continue };
            let Some(screen) = user_data.data.as_ref().and_then(|d| d.downcast_ref::<Screen>()) else { continue };
            // No input on the frame it was asked on, so it shows that screen even if another is up now.
            let snap = ctx.load_texture("swipe snap", (*image).clone(), egui::TextureOptions::LINEAR);
            self.swipe.snaps.retain(|(k, _)| k != screen);
            self.swipe.snaps.push((screen.clone(), snap));
        }
        // Only the screens Back can reach (and this one) are kept.
        let (here, back) = (&self.here, &self.back);
        self.swipe.snaps.retain(|(k, _)| k == here || back.iter().any(|(s, _)| s == k));
        if self.swipe.seen != self.here {
            self.swipe.seen = self.here.clone();
            self.swipe.arrived = Some(now);
            self.swipe.due = Some(now + Duration::from_millis(800));
        }
        let touched = ctx.input(|i| {
            i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { .. } | egui::Event::MouseWheel { .. } | egui::Event::Key { .. } | egui::Event::Text(_)))
        });
        if touched {
            self.swipe.due = Some(now + Duration::from_millis(400));
        }
        let Some(due) = self.swipe.due else { return };
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        // Not mid-swipe or mid-fade: the picture is of the page as it stands.
        if self.swipe.x > 0.0 || self.swipe.handoff.is_some() || self.changed_at.is_some() || self.onboarding {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(self.here.clone())));
        let young = self.swipe.arrived.is_some_and(|t| now - t < Duration::from_secs(10));
        self.swipe.due = young.then(|| now + Duration::from_secs(2));
    }

    /// The screen before shows through the pulled page the further it goes, and after going back its picture
    /// fades into the live page (which may have scrolled to the slide it was left on).
    fn cross_fade(&mut self, ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let (key, k, alpha, clip) = if self.swipe.x > 0.0 {
            let k = self.swipe.x / rect.width();
            let Some((s, _)) = self.back.last() else { return };
            (s, k, k, rect.translate(Vec2::new(self.swipe.x, 0.0)).intersect(rect))
        } else if let Some(at) = self.swipe.handoff {
            let t = at.elapsed().as_secs_f32() / 0.3;
            if t >= 1.0 {
                self.swipe.handoff = None;
                return;
            }
            ctx.request_repaint();
            (&self.here, 1.0, 1.0 - t * t, rect)
        } else {
            return;
        };
        let Some((_, snap)) = self.swipe.snaps.iter().find(|(s, _)| s == key) else { return };
        // Dimmed as the picture under the page is, so the two match.
        let tint = Color32::from_gray(255 - (90.0 * (1.0 - k)) as u8).gamma_multiply(alpha);
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("swipe fade")))
            .with_clip_rect(clip)
            .image(snap.id(), rect.translate(Vec2::new(-(1.0 - k) * rect.width() * 0.25, 0.0)), whole, tint);
    }

    /// Moves everything drawn on the page (not the background under it, from `from` on) by the swipe.
    fn shift_page(&self, ctx: &egui::Context, from: egui::layers::ShapeIdx) {
        if self.swipe.x <= 0.0 {
            return;
        }
        let by = egui::emath::TSTransform::from_translation(Vec2::new(self.swipe.x, 0.0));
        let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
        ctx.graphics_mut(|g| {
            let page = g.entry(egui::LayerId::background());
            let end = page.next_idx();
            page.transform_range(from, end, by);
            for layer in layers.into_iter().filter(|l| *l != egui::LayerId::background()) {
                g.entry(layer).transform(by);
            }
        });
    }

    fn test_script(&mut self, ctx: &egui::Context) {
        let dir = std::path::PathBuf::from(std::env::var_os("MSG_SHOT_DIR").unwrap_or_default());
        for event in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot { image, user_data, .. } = event {
                if let Some(name) = user_data.data.as_ref().and_then(|d| d.downcast_ref::<String>()) {
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    let _ = image::save_buffer(dir.join(format!("{name}.png")), &bytes, image.size[0] as u32, image.size[1] as u32, image::ColorType::Rgba8);
                }
            }
        }
        let Some((started, steps)) = self.script.as_mut() else { return };
        let now = started.elapsed().as_secs_f64();
        let due: Vec<String> = steps.iter().take_while(|(t, _)| *t <= now).map(|(_, a)| a.clone()).collect();
        steps.drain(..due.len());
        for action in due {
            match action.split_once('=') {
                Some(("shot", name)) => ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(name.to_string()))),
                Some(("tab", name)) => self.open_tab(name),
                // Beta (119): words in Settings' find field, + for a space.
                Some(("find", words)) => ctx.data_mut(|d| {
                    d.insert_temp(egui::Id::new("settings find"), words.replace('+', " "));
                    d.insert_temp(egui::Id::new("settings find scroll"), true);
                }),
                // Beta (86): Settings › Favorites › Check e621.
                _ if action == "checkDeleted" => {
                    let ids = self.fav.items.iter().filter(|s| s.site_id == "E621").map(|s| super::slide::id_text(&s.id)).collect();
                    favorites::check_deleted(&self.engine, self.tx.clone(), ids);
                }
                // Beta (82): the slide on the screen into a collection (made if new), or the favorites of one.
                Some(("collect", name)) => {
                    if let Some(slide) = self.current() {
                        self.new_collection(name);
                        self.toggle_in_collection(name, &slide);
                    }
                }
                Some(("collection", name)) => {
                    self.fav_collection = Some(name.to_string());
                    self.open_favorites(true);
                    self.apply_favorite_filter();
                }
                // Home › Following: pause or read again (beta).
                Some(("pause", tags)) => self.toggle_pause(tags),
                // Beta (93): a saved pool's cover clicked (at its place).
                Some(("pool", id)) => self.open_saved_pool(id.parse().unwrap_or(0), false),
                // Beta (94): the pools page browsing e621, with words for the name (+ for a space).
                Some(("browsePools", words)) => {
                    self.browse_pools = true;
                    self.pool_filter = words.replace('+', " ");
                    self.act(ctx, "openPools");
                }
                // Beta (90): the pool being read as CBZ.
                _ if action == "cbz" => {
                    if let Some(id) = self.pool_being_read() {
                        self.save_pool_cbz(id);
                    }
                }
                // Hottest that many periods back (beta).
                Some(("hot", back)) => {
                    self.hot_back = back.parse().unwrap_or(0);
                    self.open_hot();
                }
                // Home › Follow many at once (beta), with spaces between the names.
                Some(("follow", names)) => {
                    self.follow_box = names.to_string();
                    self.follow_pasted();
                }
                Some(("size", size)) => {
                    if let Some((w, h)) = size.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
                    }
                }
                Some(("theme", name)) => {
                    let key = if theme::THEMES.iter().any(|th| th.0 == name) { "themeName" } else { "appTheme" };
                    self.set(key, json!(name));
                    self.apply_theme(ctx);
                }
                _ if action == "drawer" => self.drawer_forced = !self.drawer_forced,
                // The drawer's "Similar posts" link (beta).
                _ if action == "similar" => {
                    if let Some(id) = self.current().and_then(|s| s.id.as_u64()) {
                        session::similar(&self.engine, self.tx.clone(), id);
                    }
                }
                // The reading list read now for new posts (beta 23).
                _ if action == "notifyNow" => self.check_new_posts(),
                // The PIN typed on the lock page (beta 115).
                Some(("pin", pin)) => {
                    let right = self.try_pin(pin);
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("pin entry").with("wrong"), !right));
                }
                // The command palette with these words typed (+ for a space), and its picked row run (beta 120).
                Some(("palette", text)) => self.palette = Some(Palette { text: text.replace('+', " "), ..Default::default() }),
                _ if action == "paletteEnter" => {
                    if let Some(p) = self.palette.as_ref() {
                        if let Some((_, _, command)) = self.palette_rows(&p.text.clone()).into_iter().nth(p.picked) {
                            self.run_command(ctx, command);
                        }
                    }
                }
                // The artist page of the slide on the screen (beta 29), and its best posts.
                _ if action == "artist" => {
                    if let Some((name, site)) = self.current().and_then(|s| Some((super::settings_ui::artist_of(&s)?, Site::from_id(&s.site_id)?))) {
                        self.open_artist(&name, site);
                    }
                }
                _ if action == "artistBest" => {
                    if let Some(page) = self.artist.clone() {
                        self.start_search_on(&best_of(&page.name), Some(page.site));
                    }
                }
                _ if action == "next" => self.move_by(1),
                _ if action == "prev" => self.move_by(-1),
                _ if action == "quit" => std::process::exit(0),
                _ => self.act(ctx, &action),
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn test_hook(&mut self, ctx: &egui::Context) {
        let Some((path, started, sent)) = self.hook.as_mut() else { return };
        for event in ctx.input(|i| i.events.clone()) {
            // Its own has no data (the swipe's pictures and the script's shots have).
            if let egui::Event::Screenshot { image, user_data, .. } = event {
                if user_data.data.is_some() {
                    continue;
                }
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                let _ = image::save_buffer(&*path, &bytes, image.size[0] as u32, image.size[1] as u32, image::ColorType::Rgba8);
                self.store.flush();
                std::process::exit(0);
            }
        }
        let after: u64 = std::env::var("MSG_SHOT_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
        if !*sent && started.elapsed() > Duration::from_secs(after) {
            *sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        // A warning (the sound output changed) stays at the top in the accent colour until it is read.
        if let Some(text) = self.alert.clone() {
            let t = tok(ctx);
            egui::Area::new(egui::Id::new("alert")).anchor(egui::Align2::CENTER_TOP, [0.0, 72.0]).order(egui::Order::Foreground).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).fill(t.accent).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.label(RichText::new(format!("⚠  {text}")).color(t.base).strong());
                    if theme::button(ui, "OK").clicked() {
                        self.alert = None;
                    }
                });
            });
        }
        self.notices.retain(|(_, at)| at.elapsed() < Duration::from_secs(9));
        if self.notices.is_empty() {
            return;
        }
        // In the slideshow at the left above the player; on the pages at the bottom in the middle, where nothing else is.
        let slideshow = !self.covered() && !self.onboarding;
        let (place, offset) = if slideshow { (egui::Align2::LEFT_BOTTOM, [12.0, -80.0]) } else { (egui::Align2::CENTER_BOTTOM, [0.0, -24.0]) };
        egui::Area::new(egui::Id::new("toasts")).anchor(place, offset).show(ctx, |ui| {
            for (text, _) in &self.notices {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(text);
                });
            }
        });
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn paint_fit(ui: &egui::Ui, rect: egui::Rect, texture: &egui::TextureHandle, size: [usize; 2], alpha: f32, radius: f32) {
    let (w, h) = (size[0] as f32, size[1] as f32);
    let scale = (rect.width() / w).min(rect.height() / h);
    media::paint(ui, egui::Rect::from_center_size(rect.center(), Vec2::new(w * scale, h * scale)), texture, size, alpha, radius);
}

/// The word being typed at the end of the search (without its - or ~). None after a space.
fn typed_word(query: &str) -> Option<&str> {
    let word = query.rsplit(char::is_whitespace).next()?.trim_start_matches(['-', '~']);
    (!word.is_empty()).then_some(word)
}

/// The search with the tag in place of the word being typed, and a space after it for the next one.
fn with_tag(query: &str, tag: &str) -> String {
    let start = query.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
    let prefix: String = query[start..].chars().take_while(|c| *c == '-' || *c == '~').collect();
    format!("{}{prefix}{tag} ", &query[..start])
}

/// Beta (82): how a collection keeps a post: its site and id.
pub fn post_key(slide: &Slide) -> String {
    format!("{}/{}", slide.site_id, super::slide::id_text(&slide.id))
}

/// The heart of a favorite, in the corner of its picture.
fn fave_mark(ui: &egui::Ui, picture: egui::Rect) {
    let t = tok(ui.ctx());
    let box_ = egui::Rect::from_min_size(egui::pos2(picture.right() - 36.0, picture.top() + 10.0), Vec2::splat(26.0));
    theme::badge(ui, box_, theme::heart_text(true), theme::heart_font(true, 14.0), t.accent);
}

fn category_color(category: &str, t: &theme::Tokens) -> Color32 {
    match category {
        "artist" => t.apricot,
        "copyright" => t.lavender,
        "character" => Color32::from_rgb(0x7f, 0xc9, 0x9b),
        "species" => t.accent,
        "meta" => t.muted,
        "lore" => Color32::from_rgb(0x8f, 0xb8, 0x8a),
        "invalid" => Color32::from_rgb(0xff, 0x6b, 0x6b),
        _ => t.text2,
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.keep_mosaic();
        // Whatever changed the screen last frame (a button, a hotkey, a search) is noted here, before Esc is read.
        let now = self.screen();
        if now != self.here {
            self.changed_at = Some(Instant::now());
            if self.here.settings && !now.settings {
                self.renew_search();
            }
        }
        if let Some(window) = self.window.filter(|_| self.title_theme != Some(ctx.theme())) {
            self.title_theme = Some(ctx.theme());
            theme::paint_title_bar(window, tok(&ctx), ctx.theme() == egui::Theme::Dark);
        }
        note(&mut self.back, &mut self.here, now, self.replaced.take());
        // A key being recorded stops the hotkeys, so it ends whichever way the settings page is left.
        if !self.show_settings {
            self.recording = None;
        }
        self.media.poll(&ctx);
        self.watch_puryfi();
        self.handle_messages();
        // Beta (23): notifications only while MSG isn't in front (minimized, it goes to the notification area: tray.rs);
        // a click on a notification shows the reading list.
        if self.flag("betaTray") && self.saver.is_none() {
            super::tray::set_focused(ctx.input(|i| i.focused && i.viewport().minimized != Some(true)));
            if super::tray::take_open_home() {
                self.open_reading();
            }
        }
        // Beta (115): only the PIN until it is typed: no pictures, no keys, no slideshow. The screensaver is only dark.
        if self.locked {
            if self.saver.is_some() {
                self.saver_input(&ctx);
                ctx.set_cursor_icon(egui::CursorIcon::None);
                egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::BLACK)).show(ui, |_| {});
            } else {
                egui::CentralPanel::default().frame(egui::Frame::NONE.fill(tok(&ctx).base)).show(ui, |ui| self.lock_page(ui));
            }
            self.test_hook(&ctx);
            self.test_script(&ctx);
            return;
        }
        // The screensaver's keys only end it (beta 122).
        if self.saver.is_some() {
            self.saver_input(&ctx);
        } else {
            self.palette_keys(&ctx);
            self.handle_keys(&ctx);
            // Beta (113): the controller's buttons, only while MSG has the focus (not while a game in front has it).
            let pressed = super::gamepad::take();
            if ctx.input(|i| i.focused) {
                for action in pressed {
                    self.act(&ctx, action);
                }
            }
        }
        // A size set with Ctrl + and Ctrl − (egui's own keys) or the slider is kept for the next start.
        if (ctx.zoom_factor() as f64 - self.number("uiScale")).abs() > 0.001 {
            self.set("uiScale", json!(ctx.zoom_factor()));
        }
        // Beta (55, 56): what has been looked at is written down now and then, and when MSG closes.
        if self.viewed_changed.is_some_and(|at| at.elapsed() > Duration::from_secs(20)) {
            self.viewed_changed = None;
            self.viewed.save();
        }
        if self.flag("gestures") && !self.bare() {
            self.swipe_back(&ctx);
        }
        self.snapshot(&ctx);
        self.tick(&ctx);
        self.preload();
        self.ask_tag_groups();

        self.ambient(ui, ctx.content_rect());
        if self.swipe.x > 0.0 {
            let rect = ctx.content_rect();
            let k = self.swipe.x / rect.width();
            // The screen before, as it was left: it comes from a little to the left and brightens as the page goes.
            let under = self.back.last().and_then(|(s, _)| self.swipe.snaps.iter().find(|(k, _)| k == s));
            if let Some((_, snap)) = under {
                let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(snap.id(), rect.translate(Vec2::new(-(1.0 - k) * rect.width() * 0.25, 0.0)), whole, Color32::WHITE);
                ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha((90.0 * (1.0 - k)) as u8));
            }
            let edge = rect.translate(Vec2::new(self.swipe.x, 0.0));
            ui.painter().add(egui::Shadow { offset: [0, 0], blur: 40, spread: 0, color: Color32::from_black_alpha(110) }.as_shape(edge, 0));
        }
        let page_from = ctx.graphics_mut(|g| g.entry(egui::LayerId::background()).next_idx());
        if self.onboarding {
            if ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)) {
                self.onboarding = false;
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.onboarding_page(ui));
            self.test_hook(&ctx);
            self.test_script(&ctx);
            return;
        }
        // The pages have the rail, and a toolbar over them (settings over pools over the mosaic; Back returns there).
        self.keep_mosaic();
        if self.bare() {
            ctx.set_cursor_icon(egui::CursorIcon::None);
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.viewer(ui));
        } else if self.covered() || self.current_ref().is_none() {
            egui::Panel::left("rail").exact_size(RAIL_SPACE).resizable(false).show_separator_line(false).frame(egui::Frame::NONE).show(ui, |ui| self.rail(ui));
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                if self.show_settings {
                    self.settings_page(ui);
                } else if self.show_pools {
                    ui.add_space(TOP_INSET);
                    self.pools_page(ui);
                } else if self.show_mosaic {
                    self.mosaic_page(ui);
                } else {
                    self.viewer(ui);
                }
            });
            if !self.show_settings {
                self.toolbar(&ctx);
            }
        } else {
            self.slideshow(ui);
        }
        self.shift_page(&ctx, page_from);
        self.cross_fade(&ctx);
        self.page_fade(&ctx);
        self.test_hook(&ctx);
        self.test_script(&ctx);
        if !self.bare() {
            self.toasts(&ctx);
            self.palette(&ctx);
        }
        self.second_screen(&ctx);
    }

    /// The pages only: the slideshow's strip (`roll.rs`) takes the touchpad as it comes.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.covered() || self.current_ref().is_none() {
            if let Some(after) = self.spike.filter(&mut raw.events, Instant::now()) {
                ctx.request_repaint_after(after);
            }
        } else if std::mem::take(&mut self.spike).last.is_some() {
            raw.events.push(touch(egui::TouchPhase::End));
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(player) = self.video.as_mut() {
            player.shutdown(gl);
        }
        media::clear_video_files();
        super::tray::stop();
        self.store.flush();
        if self.viewed_changed.is_some() {
            self.viewed.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(y: f32) -> egui::Event {
        egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, y), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE }
    }

    /// What one frame `ms` after the one before passes on of these events: the steps and the touch's phases.
    fn frame(spike: &mut Spike, t: &mut Instant, events: Vec<egui::Event>, ms: u64) -> (Vec<f32>, Vec<egui::TouchPhase>) {
        *t += Duration::from_millis(ms);
        let mut events = events;
        spike.filter(&mut events, *t);
        let steps = events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, phase: egui::TouchPhase::Move, .. } = e { Some(delta.y) } else { None }).collect();
        let phases = events.iter().filter_map(|e| if let egui::Event::MouseWheel { phase, delta, .. } = e { (*delta == Vec2::ZERO).then_some(*phase) } else { None }).collect();
        (steps, phases)
    }

    /// Frames 8 ms apart until the touch ends: how far the page went.
    fn settle(spike: &mut Spike, t: &mut Instant) -> f32 {
        let mut gone = 0.0;
        if spike.last.is_none() {
            return gone;
        }
        for _ in 0..100 {
            let (steps, phases) = frame(spike, t, vec![], 8);
            gone += steps.iter().sum::<f32>();
            if phases.contains(&egui::TouchPhase::End) {
                return gone;
            }
        }
        panic!("the touch did not end: owed {} rate {} last {:?}", spike.owed, spike.rate, spike.last.map(|l| *t - l));
    }

    #[test]
    fn touchpad_scrolling_on_the_pages_has_no_jumps() {
        let t = &mut Instant::now();
        // From the recording: -2.79, +3.31, -2.25 is one flick down. The touch is told first, so egui moves the
        // page by what it is given without easing it in.
        let spike = &mut Spike::default();
        let (steps, phases) = frame(spike, t, vec![wheel(-2.79), wheel(3.31), wheel(-2.25)], 0);
        assert_eq!(phases, [egui::TouchPhase::Start]);
        let gone = steps.iter().sum::<f32>() + settle(spike, t);
        assert!((gone + 5.04).abs() < 1e-4, "{gone}");

        // Going back up for real: the held event comes through with the next one.
        let spike = &mut Spike::default();
        let (mut gone, _) = (frame(spike, t, vec![wheel(-1.5)], 8).0.iter().sum::<f32>(), 0);
        gone += frame(spike, t, vec![wheel(3.01)], 8).0.iter().sum::<f32>();
        gone += frame(spike, t, vec![wheel(5.05)], 8).0.iter().sum::<f32>();
        gone += settle(spike, t);
        assert!((gone - 6.56).abs() < 1e-4, "{gone}");

        // A mouse's notch passes as it is.
        let spike = &mut Spike::default();
        assert_eq!(frame(spike, t, vec![wheel(-1.0)], 8), (vec![-1.0], vec![]));

        // Windows coasts in events 25 ms apart; frames come every 8 ms, and the page moves on each of them.
        let spike = &mut Spike::default();
        let mut moves = vec![];
        for n in 1..=24 {
            // The events due by this frame since the one before: in frames 4, 7, 10 …
            let events = if (n * 8) / 25 != ((n - 1) * 8) / 25 { vec![wheel(-4.1)] } else { vec![] };
            moves.push(frame(spike, t, events, 8).0.iter().sum::<f32>());
        }
        // From the second event on (the first has nothing before it to be spread over), every frame moves
        // about as much: as the events come, a frame would move 4.1 lines and the next two nothing.
        let even = &moves[6..];
        assert!(even.iter().all(|s| (-2.0..-0.8).contains(s)), "{moves:?}");

        // Windows' coasting gathered into big events 83 ms apart (from the log) goes, spread out.
        let spike = &mut Spike::default();
        let mut moves = vec![frame(spike, t, vec![wheel(-1.5)], 8).0.iter().sum::<f32>()];
        for n in 1..=40 {
            let events = match n {
                4 => vec![wheel(-8.21)],
                14 => vec![wheel(-16.58)],
                24 => vec![wheel(-12.13)],
                _ => vec![],
            };
            moves.push(frame(spike, t, events, 8).0.iter().sum::<f32>());
        }
        let gone = moves.iter().sum::<f32>() + settle(spike, t);
        assert!((gone + 38.42).abs() < 1e-3, "{gone}");
        assert!(moves.iter().all(|m| m.abs() < 3.0), "{moves:?}");

        // Windows' late coasting: one big event long after the fingers lifted, then a trickle. Nothing moves.
        let spike = &mut Spike::default();
        frame(spike, t, vec![wheel(-1.5)], 8);
        settle(spike, t);
        assert_eq!(frame(spike, t, vec![wheel(-65.23)], 250), (vec![], vec![]));
        assert_eq!(frame(spike, t, vec![wheel(-0.12)], 10), (vec![], vec![]));
        assert_eq!(frame(spike, t, vec![wheel(-7.31)], 300), (vec![], vec![]));
        // But a new flick goes, and so does Windows' first coasting event right after the fingers.
        let (steps, phases) = frame(spike, t, vec![wheel(-2.5)], 300);
        assert_eq!((steps, phases), (vec![-2.5], vec![egui::TouchPhase::Start]));
        let gone = frame(spike, t, vec![wheel(-7.0)], 8).0.iter().sum::<f32>() + settle(spike, t);
        assert!((gone + 7.0).abs() < 1e-4, "{gone}");
    }

    #[test]
    fn a_suggestion_replaces_the_word_being_typed() {
        assert_eq!(typed_word("cat -do"), Some("do"));
        assert_eq!(typed_word("cat "), None);
        assert_eq!(with_tag("land", "landscape"), "landscape ");
        assert_eq!(with_tag("cat -do", "dog"), "cat -dog ");
        assert_eq!(with_tag("cat ~ö", "öland"), "cat ~öland ");
    }

    #[test]
    fn closing_a_page_is_a_step_back_and_a_replaced_search_is_kept() {
        let home = Screen::default();
        let page = Screen { settings: true, ..Screen::default() };
        let a = Screen { search: Some("a".into()), ..Screen::default() };
        let (mut back, mut here) = (vec![], home.clone());

        note(&mut back, &mut here, page.clone(), None::<u8>);
        assert!(back.len() == 1 && here == page);
        note(&mut back, &mut here, home.clone(), None);
        assert!(back.is_empty() && here == home);

        // Home from a search looks like returning, but the search can still be gone back to.
        note(&mut back, &mut here, a.clone(), None);
        note(&mut back, &mut here, home.clone(), Some(1));
        assert!(back.len() == 2 && back[1].0 == a && back[1].1 == Some(1));

        // The same screen with its search read again is no new screen.
        note(&mut back, &mut here, home, Some(2));
        assert_eq!(back.len(), 2);
    }

    #[test]
    fn transitions_start_at_the_old_picture_and_end_at_the_new() {
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 50.0));
        let (was, now) = (area.shrink(5.0), area.shrink(10.0));
        for (style, _) in TRANSITIONS {
            let [old, new] = transition(style, 0.0, true, was, now, area);
            assert!(old.1 > 0.99 && old.0 == was, "{style} starts with the old one whole");
            assert!(new.1 < 0.01 || new.0.left() >= area.right(), "{style} starts with the new one hidden");
            let [_, new] = transition(style, 1.0, true, was, now, area);
            assert!(new.1 > 0.99 && new.0 == now && new.2.contains_rect(now), "{style} ends with the new one in place");
        }
        // Back to the one before, the new one comes from the left.
        assert!(transition("slide", 0.0, false, was, now, area)[1].0.right() <= area.left());
        // Beta (92): a page turned forward folds from its right edge to its left, the flap within the page.
        assert_eq!(page_fold(0.0, 100.0, 0.0), (100.0, 100.0));
        assert_eq!(page_fold(0.0, 100.0, 0.25), (75.0, 50.0));
        assert_eq!(page_fold(0.0, 100.0, 0.75), (25.0, 0.0));
        assert_eq!(page_fold(0.0, 100.0, 1.0), (0.0, 0.0));
        assert_eq!(page_fold(100.0, 0.0, 0.25), (25.0, 50.0));
    }

    #[test]
    fn the_slide_clock_stands_while_paused() {
        let (shown, s) = (Instant::now(), Duration::from_secs);
        // Paused 3 s into the slide, played again at 10 s: 3 s gone, as when it was paused.
        assert_eq!(shown + s(10) - resumed(shown, shown + s(3), shown + s(10)), s(3));
        // A slide that came while paused starts from nothing.
        assert_eq!(resumed(shown + s(5), shown + s(3), shown + s(10)), shown + s(10));
    }

    #[test]
    fn ken_burns_moves_within_its_range() {
        let place = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 100.0));
        assert_eq!(ken_burns(place, "in", 0.0, 7), place);
        assert_eq!(ken_burns(place, "out", 1.0, 7), place);
        assert!((ken_burns(place, "in", 1.0, 7).width() - 112.0).abs() < 0.01 && (ken_burns(place, "pan", 0.5, 7).center() - place.center()).length() < 0.01);
        // Mixed takes the same one for the same picture.
        assert_eq!(ken_burns(place, "mixed", 0.3, 42), ken_burns(place, "", 0.3, 42));
    }
}
