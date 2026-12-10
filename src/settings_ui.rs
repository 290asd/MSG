// The settings page, the saved pools page and the mosaic page.
use super::app::{App, Mode, Tab, Unlock, TOP_INSET};
use super::hotkeys::{self, ACTIONS};
use super::logo;
use super::media::State;
use super::sites::Site;
use super::slide::{MediaType, Slide};
use super::theme::{self, icon, tok};
use eframe::egui::{self, RichText, Vec2};
use serde_json::{json, Value};

/// A pool on the pools page: the cover, and the name and page count under it.
const POOL_TILE: Vec2 = Vec2::new(160.0, 270.0);
const POOL_COVER: f32 = 210.0;
const POOL_GAP: f32 = 14.0;
/// The space between the mosaic's pictures.
const THUMB_GAP: f32 = 6.0;
const TILE_RADIUS: u8 = 8;
/// Beta (29): the height of the artist page's head over its mosaic.
const ARTIST_HEAD: f32 = 96.0;

/// Settings › Beta: what is being tried out (CLAUDE.md, "Tiekartta ja beta"). Each one is off until turned on, and
/// they are grouped like the settings, in the settings' order: (group, key, label).
const BETA: &[(&str, &str, &str)] = &[
    ("Appearance", "betaSettingsFind", "Find a setting: a field above the settings' sections, and the sections that have it"),
    ("Home", "betaFollowImport", "Follow many at once: paste a list of artists or tags (Home › Following)"),
    ("Home", "betaHotDays", "Hottest of earlier days, weeks …: ◀ and ▶ by the Hottest switch"),
    ("Home", "betaFollowTools", "Following: find, sort A–Z, and pause a followed search (kept on the list, but not read)"),
    ("Home", "betaE621Follows", "What you follow on e621 into the reading list (tag subscriptions and saved searches), and Follow can subscribe there too (needs your e621 login)"),
    ("Home", "betaTray", "New posts as Windows notifications, and MSG's icon in the notification area: minimized, MSG waits there"),
    ("Home", "betaThrowback", "Throwback: the front page mosaic starts with favorites posted on this day in earlier years, or one old favorite"),
    ("Search", "betaSeen", "Seen posts and a history: what was looked at in the slideshow is dimmed in mosaics, and History in the side bar"),
    ("Search", "betaPrivate", "Private: no search history and nothing kept in the disk cache while this is on"),
    ("Search", "betaSimilar", "Similar posts in a post's links (e621)"),
    ("Search", "betaArtistPage", "An artist's page: their newest or best posts, their own sites and Follow (the artist's name on a picture, or Artist in a post's links)"),
    ("Filtering", "betaPuryfi", "Censored pictures: PuryFi, the browser extension, censors each picture before MSG shows it (each picture goes to PuryFi in your browser)"),
    ("Filtering", "betaBlurExplicit","Blur explicit posts in mosaics until the pointer is over them"),
    ("Filtering", "betaBlacklistLines", "Blacklist as on e621: a line hides a post when all of it matches, with -tag, ~tag, rating:, type: and score:"),
    ("Slideshow", "betaLongImages", "Long pictures (comic strips, webtoons) fitted to the width and gone down while they are shown, for longer"),
    ("Slideshow", "betaNotes", "Notes and translations over the picture (e621, Danbooru): the pointer over a box shows its text"),
    ("Slideshow", "betaDescription", "The post's description in the side panel, above its tags (e621 and Philomena sites; not for favorites)"),
    ("Slideshow", "betaScreensaver", "A screensaver: MSG.scr shows your favorites while the computer rests"),
    ("Slideshow", "betaSecondScreen", "Two screens: the slideshow in a window of its own on the other screen, and the mosaic here follows it row by row (a click shows that picture there)"),
    ("Slideshow", "betaWallpaper", "The picture as your desktop's wallpaper (B, or the side panel's button), and a random favorite there every so often"),
    ("Slideshow", "betaPresent","Presenting (F5): only posts their sites rated safe, in fullscreen with nothing over them; only ← → and Space work until F5 again"),
    ("Slideshow", "betaFitModes", "Ways to fit the picture: fill, width, height, own size, not larger (F and the side panel's button go through them)"),
    ("Slideshow", "betaTransitions", "Transitions: how the next picture comes in (follows the Animations speed, Settings › Appearance)"),
    ("Slideshow", "betaKenBurns", "Slow movement on the pictures while they are shown"),
    ("Slideshow", "betaSlideTime", "Time by the picture: comic pages and text twice as long, a gif to the end of its animation"),
    ("Slideshow", "betaInfoLine", "An info line in the corner: artist, score, day and the place in the list"),
    ("Slideshow", "betaShuffle", "Shuffle any list, from a hotkey or the side panel"),
    ("Slideshow", "betaTempoKeys", "+ and − change the seconds a slide"),
    ("Slideshow", "betaVideoKeys", "Videos from the keyboard: Shift+← and Shift+→ go 5 s back and forward, [ and ] change the speed (0.25× to 3×, until MSG closes)"),
    ("Slideshow", "betaDataSaver", "Data saver for a slow connection: the sites' smaller copies of pictures instead of the originals (not gifs), e621's videos at 480p or 720p, and no videos loaded ahead (downloads stay original)"),
    ("Slideshow", "betaFileActions", "Copy the post's link and show the file in its folder, from hotkeys or the side panel"),
    ("Sites & accounts", "betaPhilomena", "Furbooru, Manebooru and Ponybooru among the sites (Philomena sites like Derpibooru)"),
    ("Sites & accounts", "betaWallhaven", "Wallhaven among the sites: wallpapers, safe and sketchy ones (its search gives no tags, so the blacklist sees only the category)"),
    ("Sites & accounts", "betaPaheal", "Rule34.paheal among the sites (it has no ratings or scores, so all of it counts as explicit)"),
    ("Sites & accounts", "betaInkbunny", "Inkbunny among the sites, as a guest (its search gives no keywords, so the blacklist sees only the artist and the kind)"),
    ("Sites & accounts", "betaCustomSites", "Sites of your own: any Danbooru, Moebooru, Gelbooru 0.2, Philomena or Shimmie booru by its address"),
    ("Sites & accounts", "betaPinLock", "PIN lock: MSG asks for a PIN when it starts, before it shows anything"),
    ("Sites & accounts", "betaProxy", "A proxy (HTTP) for everything MSG fetches, videos too, but not for this computer or your home network"),
    ("Sites & accounts", "betaMirrors","Other addresses for sites (mirrors), for a site that can't be reached at its own"),
    ("Sites & accounts", "betaE926", "e621 as e926: its safe-only twin, with the same accounts and favorites"),
    ("Favorites", "betaDeleted", "Favorites deleted on e621: checked from Settings › Favorites, marked, and shown alone from the site menu"),
    ("Favorites", "betaE621Sets", "Your e621 sets on the Pools page, after the saved pools, and in the side panel to put the post in a set or take it out (needs your e621 login)"),
    ("Favorites", "betaE621Votes", "Vote posts up or down on e621 from the side panel (needs your e621 login)"),
    ("Favorites", "betaCollections", "Collections: named lists of your favorites, from the side panel and the favorites' menu"),
    ("Favorites", "betaStats", "Your favorites in numbers (Settings › Favorites): the months and the commonest artists, characters, species and tags"),
    ("Favorites", "betaPoolPages", "New pages in saved pools: +3 on the pool's cover, until it is opened"),
    ("Favorites", "betaBrowsePools", "Browse e621's pools on the Pools page: the last updated first, by name, series or collection"),
    ("Favorites", "betaPoolPlace", "Saved pools remember the page you read last and open at it (Shift+click: from the first page)"),
    ("Favorites", "betaSpread", "Pools as an open book: in a wide window two upright pages side by side, and the slides go two pages at a time"),
    ("Favorites", "betaPageTurn", "Pools turn their pages like paper: drag a page from right to left for the next one, or back"),
    ("Favorites", "betaCleanup", "Clean up favorites: Delete removes the favorite on the screen at once, Ctrl+Z puts it back"),
    ("Downloads & storage", "betaDownloadFaves", "A download becomes a favorite too"),
    ("Downloads & storage", "betaNameTemplate", "Name downloads from a template, like {artist}/{id}.{ext}"),
    ("Downloads & storage", "betaXmp", "Tags inside downloaded JPEG and PNG files too, where Explorer and photo programs show them"),
    ("Downloads & storage", "betaPoolCbz", "A pool as one CBZ file for comic readers: the side panel's book button while you read an e621 pool"),
    ("Downloads & storage", "betaSpeedLimit","A speed limit for downloads: the Download button, Download all and the offline copies together"),
    ("Hotkeys", "betaKeyCombos", "One key, several actions: the picture's own go first and moving to another picture last, so a key for Fave and Next faves the one on the screen"),
    ("Hotkeys", "betaGamepad", "A game controller (Xbox-style, through Windows): the slideshow from the couch"),
    ("Hotkeys", "betaPalette", "Command palette (Ctrl+K): find an action, a page, a settings section or a saved search by its name, or search for what you typed"),
];

pub const TABS: [(Tab, char, &str); 11] = [
    (Tab::Appearance, icon::PALETTE, "Appearance"),
    (Tab::Home, icon::HOME, "Home"),
    (Tab::Search, icon::SEARCH, "Search"),
    (Tab::Filtering, icon::FILTERS, "Filtering"),
    (Tab::Slideshow, icon::SLIDESHOW, "Slideshow"),
    (Tab::Sites, icon::SITES, "Sites & accounts"),
    (Tab::Favorites, icon::HEART, "Favorites"),
    (Tab::Storage, icon::DOWNLOAD, "Downloads & storage"),
    (Tab::Hotkeys, icon::KEYBOARD, "Hotkeys"),
    (Tab::Beta, icon::BETA, "Beta"),
    (Tab::About, icon::INFO, "About"),
];

impl App {
    /// The test script's way to a section of the settings.
    pub fn open_tab(&mut self, name: &str) {
        if let Some((tab, _, _)) = TABS.iter().find(|(_, _, n)| n.eq_ignore_ascii_case(name)) {
            self.tab = *tab;
        }
    }

    fn check(&mut self, ui: &mut egui::Ui, key: &str, label: &str) -> bool {
        let mut on = self.flag(key);
        let changed = theme::row(ui, label, |ui| theme::toggle(ui, &mut on).changed());
        if changed {
            self.set(key, json!(on));
        }
        changed
    }

    fn line(&mut self, ui: &mut egui::Ui, key: &str, label: &str, secret: bool) {
        let mut text = self.text(key);
        if theme::row(ui, label, |ui| ui.add(egui::TextEdit::singleline(&mut text).password(secret).desired_width(280.0)).changed()) {
            self.set(key, json!(text.trim()));
        }
    }

    fn pick_folder(&self, title: &str) -> Option<String> {
        rfd::FileDialog::new().set_title(title).pick_folder().map(|p| p.to_string_lossy().into_owned())
    }

    /// Where the daily backups go, and a backup now (the welcome page and Downloads & storage).
    fn backup_rows(&mut self, ui: &mut egui::Ui) {
        let default = self.text("backupFolder").is_empty();
        let folder = if default { "%APPDATA%\\MSG\\backups (default)".to_string() } else { self.store.backup_folder().display().to_string() };
        theme::row(ui, folder, |ui| {
            if theme::button(ui, "Back up now").clicked() {
                self.back_up();
            }
            if theme::button(ui, "Choose…").clicked() {
                if let Some(path) = self.pick_folder("Choose the backup folder") {
                    self.set("backupFolder", json!(path));
                    self.back_up();
                }
            }
            if !default && theme::button(ui, "Default").clicked() {
                self.set("backupFolder", json!(""));
                self.back_up();
            }
        });
        theme::note(ui, "Every day MSG copies your favorites, follows and settings here and keeps the 7 newest, with favorites.csv and \
            following.csv for a spreadsheet or another program. API keys are left out. Restore… (below) puts a copy back.");
        theme::note(ui, "A folder that a cloud service syncs keeps the copies if this computer breaks. Keep in mind that commercial \
            cloud services usually scan what you store (for malware and for content against their rules), may remove files or close \
            an account they think breaks their terms, and hand data to the authorities when asked. End-to-end encrypted services \
            can't read your files, and neither can anyone read encrypted copies.");
        self.backup_key_rows(ui);
    }

    /// Encrypting the backups and the key to write down; restoring a copy, or saving an encrypted file open.
    fn backup_key_rows(&mut self, ui: &mut egui::Ui) {
        let had_key = self.store.string("backupKey").and_then(|k| super::secret::parse_key(&k)).is_some();
        if self.check(ui, "backupEncrypt", "Encrypt the backups") {
            // The same key again after turning it off and on, so the one written down still opens the copies.
            if self.flag("backupEncrypt") && !had_key {
                self.set("backupKey", json!(super::secret::key_text(&super::secret::new_key())));
            }
            self.back_up();
        }
        if let Some(key) = self.store.string("backupKey").filter(|_| self.flag("backupEncrypt")) {
            theme::row(ui, RichText::new(format!("Key  {key}")).monospace().strong(), |ui| {
                if theme::button(ui, "Copy").clicked() {
                    ui.ctx().copy_text(key.clone());
                    self.notice("The key is on the clipboard.");
                }
            });
            let t = tok(ui.ctx());
            ui.label(RichText::new("The backups are now encrypted, and this key opens them. WRITE IT DOWN SOMEWHERE: WITHOUT IT YOU GET \
                NOTHING BACK. You have been warned.").color(t.accent).strong());
        }
        theme::row(ui, "Restore a copy, or save an encrypted file open", |ui| {
            for (label, action) in [("Save open…", Unlock::Open), ("Restore…", Unlock::Restore)] {
                if theme::button(ui, label).clicked() {
                    let folder = self.store.backup_folder();
                    if let Some(path) = rfd::FileDialog::new().set_title("Choose a backup").set_directory(folder).pick_file() {
                        self.open_backup(ui.ctx(), path, action, None);
                    }
                }
            }
        });
        if let Some((path, action, mut typed)) = self.unlock.take() {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let (mut open, mut cancel) = (false, false);
            theme::row(ui, format!("The key for {name}"), |ui| {
                cancel = theme::button(ui, "Cancel").clicked();
                open = theme::button(ui, "Open").clicked();
                ui.add(egui::TextEdit::singleline(&mut typed).hint_text("XXXX-XXXX-…").desired_width(300.0));
            });
            if open {
                self.open_backup(ui.ctx(), path, action, Some(typed));
            } else if !cancel {
                self.unlock = Some((path, action, typed));
            }
        }
    }

    /// Opens a backup file (with the key typed, or the backups' own) for restoring or for saving it open; asks for the
    /// key when it doesn't open.
    fn open_backup(&mut self, ctx: &egui::Context, path: std::path::PathBuf, action: Unlock, typed: Option<String>) {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => return self.notice(format!("Couldn't read {} ({e})", path.display())),
        };
        let encrypted = super::secret::is_encrypted(&bytes);
        let plain = if encrypted {
            let key = typed.as_deref().and_then(super::secret::parse_key).or_else(|| self.store.string("backupKey").and_then(|k| super::secret::parse_key(&k)));
            match key.and_then(|key| super::secret::decrypt(&key, &bytes)) {
                Some(plain) => plain,
                None => {
                    if typed.is_some() {
                        self.notice("That key doesn't open it.");
                    }
                    self.unlock = Some((path, action, typed.unwrap_or_default()));
                    return;
                }
            }
        } else {
            bytes
        };
        match action {
            Unlock::Open if !encrypted => self.notice("That file isn't encrypted."),
            Unlock::Open => {
                let name = path.file_name().map(|n| n.to_string_lossy().trim_end_matches(super::store::ENCRYPTED).to_string()).unwrap_or_default();
                if let Some(out) = rfd::FileDialog::new().set_title("Save it open").set_file_name(name).save_file() {
                    match std::fs::write(&out, &plain) {
                        Ok(()) => self.notice(format!("Saved open: {}", out.display())),
                        Err(e) => self.notice(format!("Couldn't save {} ({e})", out.display())),
                    }
                }
            }
            Unlock::Restore => match serde_json::from_slice::<Value>(&plain) {
                Ok(Value::Object(data)) => match self.restore(ctx, data) {
                    Ok(before) => self.notice(format!("Restored. The settings before it are in {}", before.display())),
                    Err(e) => self.notice(format!("Couldn't restore: {e}")),
                },
                _ => self.notice("That isn't an MSG backup (settings-<date>.json)."),
            },
        }
    }

    fn gesture_row(&mut self, ui: &mut egui::Ui) {
        self.check(ui, "gestures", "Two-finger swipes: to the right goes back, to the left opens the drawer");
    }

    fn back_up(&mut self) {
        match self.store.backup() {
            Ok(file) => self.notice(format!("Backed up to {}", file.display())),
            Err(e) => self.notice(format!("Couldn't back up to {e}")),
        }
    }

    /// The welcome page of the first start: the basics in a few lines, and whether the BooruSlideshow settings came along.
    pub fn onboarding_page(&mut self, ui: &mut egui::Ui) {
        let t = tok(ui.ctx());
        let keys = |id: &str| self.hotkeys.map.get(id).map(|codes| codes.iter().map(|&c| hotkeys::label(c)).collect::<Vec<_>>().join(" / ")).unwrap_or_default();
        let basics = [
            ("Home", "The newest posts of the searches you follow. Search for a tag and press ☆ Follow to add it.".to_string()),
            ("Search", "Type tags in the bar at the top. Suggestions come as you type; Enter takes one.".to_string()),
            ("Mosaic and slideshow", "Click a picture to open it. Enter or Space starts the slideshow, Esc goes back.".to_string()),
            ("In the slideshow", format!(
                "{} and {} change the picture, so does the wheel. {} plays or pauses, {} faves, {} shows the tags. The rest is in the drawer at the right edge (or swipe two fingers to the left).",
                keys("previous"), keys("next"), keys("playPause"), keys("favorite"), keys("toggleTags"),
            )),
            ("Settings", "Sites and accounts, hotkeys, filters and the look are behind the gear in the rail.".to_string()),
        ];
        let imported = match &self.store.broken {
            Some(aside) => Some(format!("settings.json couldn't be read, so MSG started empty. The old file is kept as {}.", aside.display())),
            None => self.store.imported.then(|| format!("Your BooruSlideshow settings and {} favorites were brought over.", self.fav.items.len())),
        };
        egui::ScrollArea::vertical().id_salt("onboarding").auto_shrink(false).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(ui.available_width().min(560.0));
                ui.add_space(theme::S6 * 2.0);
                let (logo, _) = ui.allocate_exact_size(Vec2::new(144.0, 96.0), egui::Sense::hover());
                logo::paint(ui.painter(), logo, logo::angle(ui.ctx(), self.flag("spinLogo"), true), t);
                ui.add_space(theme::S3);
                ui.label(RichText::new("Welcome to MSG").font(theme::semibold(24.0)));
                if let Some(text) = &imported {
                    ui.add_space(theme::S2);
                    ui.label(RichText::new(text).color(t.accent));
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    theme::group(ui, "", |ui| {
                        for (title, text) in &basics {
                            ui.add_space(10.0);
                            ui.label(RichText::new(*title).font(theme::medium(14.0)));
                            ui.label(RichText::new(text).color(t.text2));
                            ui.add_space(10.0);
                        }
                    });
                    theme::group(ui, "Backups: choose where they go", |ui| self.backup_rows(ui));
                    theme::group(ui, "Choices (also in Settings)", |ui| {
                        self.gesture_row(ui);
                        self.check(ui, "autoUpdate", "Install new versions when MSG starts");
                    });
                });
                ui.add_space(theme::S6);
                let start = egui::Button::new(RichText::new("Get started").font(theme::medium(15.0)).color(t.base)).fill(t.accent).min_size(Vec2::new(160.0, 40.0));
                let start = ui.add(start);
                theme::shine(ui, &start);
                if start.clicked() {
                    self.onboarding = false;
                }
                ui.add_space(theme::S6);
            });
        });
    }

    /// Beta (115): the PIN asked when MSG starts, before anything else is shown. Enter or Unlock tries it.
    pub fn lock_page(&mut self, ui: &mut egui::Ui) {
        let t = tok(ui.ctx());
        let id = egui::Id::new("pin entry");
        let mut pin: String = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
        let wrong = ui.ctx().data(|d| d.get_temp::<bool>(id.with("wrong"))).unwrap_or(false);
        let mut tried = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 190.0).max(theme::S6));
            let (logo, _) = ui.allocate_exact_size(Vec2::new(144.0, 96.0), egui::Sense::hover());
            logo::paint(ui.painter(), logo, logo::BEST, t);
            ui.add_space(theme::S3);
            ui.label(RichText::new("MSG is locked").font(theme::semibold(22.0)));
            ui.add_space(theme::S3);
            let field = ui.add(egui::TextEdit::singleline(&mut pin).password(true).hint_text("PIN").font(theme::medium(18.0)).desired_width(200.0).horizontal_align(egui::Align::Center));
            tried = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            field.request_focus();
            ui.add_space(theme::S2);
            tried |= theme::button(ui, "Unlock").clicked();
            if wrong {
                ui.add_space(theme::S2);
                ui.label(RichText::new("That isn't the PIN.").color(t.accent));
            }
        });
        if tried {
            let right = self.try_pin(&pin);
            pin.clear();
            ui.ctx().data_mut(|d| d.insert_temp(id.with("wrong"), !right));
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, pin));
    }

    /// The settings as a page that fills the window: the sections on glass at the left, the chosen one beside them.
    pub fn settings_page(&mut self, ui: &mut egui::Ui) {
        const LIST_W: f32 = 212.0;
        let ctx = ui.ctx().clone();
        let area = ui.available_rect_before_wrap();
        let list = egui::Rect::from_min_size(area.min + Vec2::new(0.0, 6.0), Vec2::new(LIST_W, area.height() - 12.0));
        super::glass::panel(ui, list, super::glass::bar(&ctx));
        let rest = egui::Rect::from_min_max(egui::pos2(list.right() + theme::S2, area.top()), area.max);
        // Beta (119): a field above the sections finds a setting by its words. Every section is drawn unseen to
        // count its matches (only while something is typed); the first section with any is opened, and its
        // first match scrolled to.
        let find_id = egui::Id::new("settings find");
        let mut words = if self.flag("betaSettingsFind") { ctx.data(|d| d.get_temp::<String>(find_id)).unwrap_or_default() } else { String::new() };
        let counts: Vec<usize> = if words.trim().is_empty() {
            Vec::new()
        } else {
            TABS.iter().map(|(tab, _, _)| {
                theme::find(&words, false);
                let mut unseen = ui.new_child(egui::UiBuilder::new().id_salt(("settings find", *tab as usize)).max_rect(rest).invisible());
                self.tab_body(&mut unseen, &ctx, *tab);
                theme::found()
            }).collect()
        };
        theme::find("", false);
        let mut typed = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(list.shrink(theme::S2)), |ui| {
            ui.horizontal(|ui| {
                if theme::icon_button(ui, icon::BACK, "Back", false).clicked() {
                    self.go_back();
                }
                ui.label(RichText::new("Settings").font(theme::semibold(15.0)));
            });
            ui.add_space(theme::S2);
            if self.flag("betaSettingsFind") {
                typed = ui.add(egui::TextEdit::singleline(&mut words).hint_text("Find a setting").desired_width(f32::INFINITY)).changed();
                if !counts.is_empty() && counts.iter().all(|&k| k == 0) {
                    theme::note(ui, "No setting has these words.");
                }
                ui.add_space(theme::S2);
            }
            for (n, (tab, glyph, name)) in TABS.into_iter().enumerate() {
                let found = counts.get(n).copied();
                let label = match found {
                    Some(k) if k > 0 => format!("{name}  ({k})"),
                    _ => name.to_string(),
                };
                if ui.add_enabled_ui(found != Some(0), |ui| theme::drawer_row(ui, glyph, &label, self.tab == tab)).inner.clicked() {
                    self.tab = tab;
                    self.recording = None;
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("settings find scroll"), true));
                }
            }
        });
        if typed {
            ctx.data_mut(|d| {
                d.insert_temp(find_id, words.clone());
                d.insert_temp(egui::Id::new("settings find scroll"), true);
            });
            // The counts are of the words before this key; the next frame opens the right section.
            ctx.request_repaint();
        }
        let scroll = ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("settings find scroll"))).unwrap_or(false);
        if scroll && !typed {
            if let Some(first) = counts.iter().position(|&k| k > 0).filter(|_| counts[self.tab as usize] == 0) {
                self.tab = TABS[first].0;
                self.recording = None;
            }
        }
        // A new section fades in quickly (0.12 s), so its switches don't seem to jump from the last section's.
        let (now, changed) = (ctx.input(|i| i.time), egui::Id::new("settings section shown"));
        let (shown, since) = ctx.data(|d| d.get_temp::<(usize, f64)>(changed)).unwrap_or((self.tab as usize, 0.0));
        let since = if shown == self.tab as usize { since } else { now };
        ctx.data_mut(|d| d.insert_temp(changed, (self.tab as usize, since)));
        let fade = if theme::fade() == 0.0 { 1.0 } else { ((now - since) / 0.12).clamp(0.0, 1.0) as f32 };
        if fade < 1.0 {
            ctx.request_repaint();
        }
        // The content in a readable width, centred in what is left. Each section is a scroll area of its own: its
        // widgets (and their animations) and its place on the page are its own.
        ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| {
            ui.multiply_opacity(fade);
            egui::ScrollArea::vertical().id_salt(("settings", self.tab as usize)).auto_shrink(false).show(ui, |ui| {
                let width = ui.available_width().min(680.0);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(width);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add_space(theme::S6);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        theme::find(&words, scroll);
                        self.tab_body(ui, &ctx, self.tab);
                        theme::find("", false);
                        ui.add_space(theme::S6);
                    });
                });
            });
        });
    }

    fn tab_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, tab: Tab) {
        match tab {
            Tab::Appearance => self.tab_appearance(ui, ctx),
            Tab::Home => self.tab_home(ui),
            Tab::Search => self.tab_search(ui),
            Tab::Filtering => self.tab_filtering(ui),
            Tab::Slideshow => self.tab_slideshow(ui),
            Tab::Sites => self.tab_sites(ui),
            Tab::Favorites => self.tab_favorites(ui),
            Tab::Storage => self.tab_storage(ui),
            Tab::Hotkeys => self.tab_hotkeys(ui, ctx),
            Tab::Beta => self.tab_beta(ui),
            Tab::About => self.tab_about(ui),
        }
    }

    fn tab_appearance(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Appearance");
        let theme_now = self.text("appTheme");
        let choices = ["dark", "light", "system"];
        theme::group(ui, "Look", |ui| {
            let name = self.text("themeName");
            let n_theme = theme::THEMES.iter().position(|th| th.0 == name).unwrap_or(0);
            let names: Vec<&str> = theme::THEMES.iter().map(|th| th.1).collect();
            if let Some(n) = theme::row(ui, "Theme", |ui| theme::choice(ui, &names, n_theme)) {
                self.set("themeName", json!(theme::THEMES[n].0));
                self.apply_theme(ctx);
            }
            if theme::THEMES[n_theme].3.is_some() {
                let chosen = choices.iter().position(|c| *c == theme_now).unwrap_or(0);
                if let Some(n) = theme::row(ui, "Mode", |ui| theme::choice(ui, &["System", "Light", "Dark"], 2 - chosen)) {
                    self.set("appTheme", json!(choices[2 - n]));
                    self.apply_theme(ctx);
                }
            }
            // Your own accent colour on any theme (accentColor; empty: the theme's own).
            let now = theme::hex_color(&self.text("accentColor")).unwrap_or(tok(ctx).accent);
            let mut rgb = [now.r(), now.g(), now.b()];
            let (own, picked) = theme::row(ui, "Accent colour", |ui| {
                let own = theme::button(ui, "Theme's own").clicked();
                (own, egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed())
            });
            if own || picked {
                let hex = if own { String::new() } else { format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]) };
                self.set("accentColor", json!(hex));
                self.apply_theme(ctx);
            }
            // The size of everything (uiScale), taken into use when let go: the window would change under the pointer.
            let held = egui::Id::new("interface size held");
            let mut zoom = ctx.data(|d| d.get_temp::<f32>(held)).unwrap_or(ctx.zoom_factor());
            let slider = theme::row(ui, "Size of the interface (also Ctrl + and Ctrl −)", |ui| ui.add(egui::Slider::new(&mut zoom, 0.75..=2.0).fixed_decimals(2)));
            if slider.dragged() {
                ctx.data_mut(|d| d.insert_temp(held, zoom));
            } else if slider.drag_stopped() || slider.changed() {
                ctx.data_mut(|d| d.remove::<f32>(held));
                ctx.set_zoom_factor(zoom);
            }
            let chosen = match self.text("animations").as_str() {
                "off" => 0,
                "slow" => 2,
                _ => 1,
            };
            if let Some(n) = theme::row(ui, "Animations", |ui| theme::choice(ui, &["Off", "Fast", "Slow"], chosen)) {
                let speed = ["off", "fast", "slow"][n];
                self.set("animations", json!(speed));
                theme::set_motion(ctx, speed);
            }
            self.check(ui, "spinLogo", "Turn the logo");
        });
        theme::group(ui, "Mosaic", |ui| {
            self.check(ui, "mosaicFirst", "Open searches and favorites as a mosaic (off: straight to the slideshow)");
            self.check(ui, "mosaicDates", "Divide mosaics by date");
        });
    }

    fn tab_home(&mut self, ui: &mut egui::Ui) {
        ui.heading("Home");
        theme::group(ui, "Front page", |ui| {
            let chosen = if self.reading_home() { 0 } else if self.hot_home() { 1 } else { 2 };
            if let Some(n) = theme::row(ui, "Show", |ui| theme::choice(ui, &["Mosaic", "Hottest", "Saved searches"], chosen)) {
                self.set("frontPage", json!(super::app::FRONT_PAGES[n]));
            }
            let periods = ["day", "week", "month", "year"];
            let chosen = periods.iter().position(|p| *p == self.text("hotPeriod")).unwrap_or(1);
            if let Some(n) = theme::row(ui, "Hottest of the last", |ui| theme::choice(ui, &["Day", "Week", "Month", "Year"], chosen)) {
                self.set("hotPeriod", json!(periods[n]));
            }
            self.check(ui, "quickCards", "Saved searches on the front page");
            let mut limit = self.auto_follow_limit();
            let hover = "The artists you have the most favorites from, two at least. Each one adds about half a second to loading the mosaic. An artist you stop following stays out.";
            if theme::row(ui, "Artists the mosaic follows automatically (0 = off)", |ui| ui.add(egui::DragValue::new(&mut limit).range(0.0..=100.0).speed(0.2).fixed_decimals(0)).on_hover_text(hover).changed()) {
                self.set("autoFollowArtists", json!(limit.round()));
            }
        });
        self.following(ui);
    }

    fn tab_search(&mut self, ui: &mut egui::Ui) {
        ui.heading("Search");
        theme::group(ui, "Searching", |ui| {
            let add = self.text("tagClick") == "add";
            if let Some(n) = theme::row(ui, "Clicking a tag", |ui| theme::choice(ui, &["Searches for it", "Adds it to the search"], if add { 1 } else { 0 })) {
                self.set("tagClick", json!(if n == 1 { "add" } else { "replace" }));
            }
            self.check(ui, "searchSortMenu", "Sort menu with the search");
            self.check(ui, "storeHistory", "Remember my searches");
            theme::row(ui, "Searches remembered so far", |ui| {
                if theme::button(ui, "Clear the history").clicked() {
                    self.set("searchHistory", json!([]));
                }
            });
        });
        self.saved_searches(ui);
    }

    fn tab_sites(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sites & accounts");
        let ticked = super::session::ticked_sites(&self.store);
        theme::group(ui, "Sites to search", |ui| {
            for site in self.sites_shown() {
                let mut on = ticked.contains(&site);
                if theme::row(ui, site.name(), |ui| theme::toggle(ui, &mut on).changed()) {
                    let map: serde_json::Map<String, Value> = Site::all().iter().map(|s| (s.id().to_string(), json!(if *s == site { on } else { ticked.contains(s) }))).collect();
                    self.set("sitesToSearch", Value::Object(map));
                }
            }
        });
        self.your_folders(ui);
        theme::group(ui, "Accounts", |ui| {
            self.line(ui, "e621Login", "e621 username", false);
            self.line(ui, "e621ApiKey", "e621 API key", true);
            self.line(ui, "derpibooruApiKey", "Derpibooru API key", true);
            self.line(ui, "tantabusApiKey", "Tantabus API key", true);
            self.line(ui, "gelbUserId", "Gelbooru user ID", false);
            self.line(ui, "gelbApiKey", "Gelbooru API key", true);
            self.line(ui, "rule34UserId", "Rule34 user ID", false);
            self.line(ui, "rule34ApiKey", "Rule34 API key", true);
            // Turning it on or off writes each key again, sealed or open (App::set).
            if self.check(ui, "encryptKeys", "Encrypt the keys in settings.json (Windows: for this user on this computer)") {
                for key in super::store::SECRETS {
                    let text = self.text(key);
                    if !text.is_empty() {
                        self.set(key, json!(text));
                    }
                }
            }
        });
        theme::note(ui, "Optional, except Rule34 (rule34.xxx → My Account → Options). Kept in settings.json on this computer; \
            encrypted, they open only for this Windows user here, so on another computer they have to be typed again. Backups leave them out.");
        theme::group(ui, "Hydrus", |ui| {
            self.line(ui, "hydrusUrl", "Client API address", false);
            self.line(ui, "hydrusKey", "Access key", true);
            theme::row(ui, "Connection", |ui| {
                if theme::button(ui, "Test").clicked() {
                    super::hydrus::check(&self.engine, &self.tx);
                }
            });
            self.check(ui, "hydrusFavorites", "Keep favorites in Hydrus too");
            let mut days = self.number("hydrusHomeDays");
            let hover = "The front page's posts are downloaded by Hydrus and shown from there first the next time, then the sites. Older ones go to Hydrus's trash when MSG starts (not favorites). 0 = off.";
            if theme::row(ui, "Keep the front page in Hydrus (days)", |ui| ui.add(egui::DragValue::new(&mut days).range(0.0..=365.0)).on_hover_text(hover).changed()) {
                self.set("hydrusHomeDays", json!(days.round()));
            }
            use std::sync::atomic::Ordering::SeqCst;
            let sending = super::hydrus::SENDING.load(SeqCst);
            let [done, failed, all] = super::hydrus::SENT.each_ref().map(|n| n.load(SeqCst));
            theme::row(ui, "Send all favorites to Hydrus", |ui| {
                if sending {
                    if theme::button(ui, "Stop").clicked() {
                        super::hydrus::STOP.store(true, SeqCst);
                    }
                } else if theme::button(ui, "Send").clicked() {
                    super::hydrus::send_all(&self.engine, &self.tx, self.fav.items.clone());
                }
            });
            if all > 0 {
                let state = if sending { "Sending" } else if super::hydrus::STOP.load(SeqCst) { "Stopped at" } else { "Done:" };
                let mut text = format!("{state} {} / {all}", done + failed);
                if failed > 0 {
                    text += &format!(" ({failed} failed)");
                }
                ui.add(egui::ProgressBar::new((done + failed) as f32 / all as f32).text(text).animate(sending));
                ui.add_space(8.0);
            }
        });
        theme::note(ui, "Your own Hydrus client (services → manage services → client api, like http://192.168.1.10:45869), with a key that may import URLs and files, edit tags and ratings, and search. Tick Hydrus under Sites to search it: nothing goes to the boorus, and system:favorites finds your favorites. A favorite is sent there with its tags and links and liked on \"favourites\"; unfaving only takes the like away.");
        theme::group(ui, "e621", |ui| {
            self.check(ui, "e621TagCategories", "Read the tag categories (artist, species …)");
        });
        theme::note(ui, "e621 no longer sends them with the posts, so they cost a request for each post you look at and for new favorites. They show the artist and sort the tags, and following artists automatically needs them. Turn off on a slow connection.");
    }

    fn tab_slideshow(&mut self, ui: &mut egui::Ui) {
        ui.heading("Slideshow");
        theme::group(ui, "Pictures", |ui| {
            let mut secs = self.number("secondsPerSlide");
            if theme::row(ui, "Seconds per slide", |ui| ui.add(egui::DragValue::new(&mut secs).range(1.0..=600.0)).changed()) {
                self.set("secondsPerSlide", json!(secs));
            }
            self.check(ui, "autoFitSlide", "Fit the picture to the window (off: at most its own size)");
            self.check(ui, "showDownloadButton", "Show the Download button");
            self.check(ui, "slideTick", "Tick on each slide change");
        });
        theme::group(ui, "Videos", |ui| {
            self.check(ui, "playVideosToEnd", "Play videos to the end before moving on");
            self.check(ui, "videoAutoplay", "Play videos automatically");
            self.check(ui, "videoAutoMute", "Start videos muted");
            self.check(ui, "audioGuard", "When the sound output changes (headphones out, a device plugged in or out), turn all sound off and warn");
            self.check(ui, "videoHwdec", "Decode videos with the graphics card (lighter, but some videos show streaks and dots; applies to the next video)");
        });
    }

    fn tab_filtering(&mut self, ui: &mut egui::Ui) {
        ui.heading("Filtering");
        theme::group(ui, "Kinds", |ui| {
            for (key, label) in [("includeImages", "Images"), ("includeGifs", "GIFs"), ("includeWebms", "Videos"), ("includeDupes", "Include duplicates (same md5)")] {
                self.check(ui, key, label);
            }
        });
        theme::group(ui, "Ratings", |ui| {
            for (key, label) in [("includeSafe", "Safe"), ("includeQuestionable", "Questionable"), ("includeExplicit", "Explicit")] {
                self.check(ui, key, label);
            }
        });
        theme::note(ui, "Applies to the next search. None of the ratings on: no rating filter.");
        let lines = self.flag("betaBlacklistLines");
        let title = if lines { "Blacklist (a line each: a tag, or tags that all have to match)" } else { "Blacklist (tags, separated by spaces or lines)" };
        theme::group(ui, title, |ui| {
            let mut text = self.text("blacklist");
            ui.add_space(theme::S2);
            if ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY).desired_rows(5)).changed() {
                self.set("blacklist", json!(text));
            }
            ui.add_space(theme::S2);
        });
        if lines {
            theme::note(ui, "As on e621: a line hides a post when all of it matches, so put tags that should hide on their own on lines of their own. \
                -tag: unless it has the tag. ~a ~b: one of them. Also rating:e, type:webm and score:<0 (or >, <=, >=, a number).");
        }
    }

    fn tab_hotkeys(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Hotkeys");
        theme::group(ui, "Touchpad", |ui| self.gesture_row(ui));
        theme::note(ui, "Click a key, then press the new one or a mouse button / the wheel (Delete clears, Esc cancels; the left button can't be bound). Fixed: Enter, Esc, 1–0 (saved searches).");
        // The key being recorded.
        if let Some((id, slot)) = self.recording.clone() {
            for event in ctx.input(|i| i.events.clone()) {
                if let Some(code) = hotkeys::mouse_code_of(&event) {
                    if let Some(codes) = self.hotkeys.map.get_mut(&id) {
                        if slot < codes.len() {
                            codes[slot] = code;
                        } else {
                            codes.push(code);
                        }
                    }
                    self.recording = None;
                    let value = self.hotkeys.to_value();
                    self.set("appHotkeys", value);
                    break;
                }
                if let egui::Event::Key { key, pressed: true, modifiers, .. } = event {
                    match key {
                        egui::Key::Escape => self.recording = None,
                        egui::Key::Delete => {
                            if let Some(codes) = self.hotkeys.map.get_mut(&id) {
                                if slot < codes.len() {
                                    codes.remove(slot);
                                }
                            }
                            self.recording = None;
                        }
                        _ => {
                            if let Some(code) = hotkeys::code_of(key, modifiers) {
                                if let Some(codes) = self.hotkeys.map.get_mut(&id) {
                                    if slot < codes.len() {
                                        codes[slot] = code;
                                    } else {
                                        codes.push(code);
                                    }
                                }
                                self.recording = None;
                            }
                        }
                    }
                    let value = self.hotkeys.to_value();
                    self.set("appHotkeys", value);
                }
            }
        }
        let shown: Vec<_> = ACTIONS.iter().filter(|a| hotkeys::beta_of(a.id).is_none_or(|beta| self.flag(beta))).collect();
        // Beta (112): what else a key does.
        let combos = self.flag("betaKeyCombos");
        if combos {
            theme::note(ui, "A key can do several things: give it to each of them. The picture's own go first, moving to another picture last.");
        }
        theme::group(ui, "", |ui| {
            for action in &shown {
                theme::row(ui, action.label, |ui| {
                    let codes = self.hotkeys.map[action.id].clone();
                    let with: Vec<&str> = shown.iter().filter(|o| combos && o.id != action.id && codes.iter().any(|c| self.hotkeys.map[o.id].contains(c))).map(|o| o.label).collect();
                    if !with.is_empty() {
                        ui.label(RichText::new(format!("with {}", with.join(", "))).small().weak());
                    }
                    if ui.small_button("+").on_hover_text("Add a key").clicked() {
                        self.recording = Some((action.id.to_string(), codes.len()));
                    }
                    for (slot, code) in codes.iter().enumerate().rev() {
                        let recording = self.recording.as_ref().is_some_and(|(i, s)| i == action.id && *s == slot);
                        if theme::chip(ui, &if recording { "press a key…".to_string() } else { hotkeys::label(*code) }, recording).clicked() {
                            self.recording = Some((action.id.to_string(), slot));
                        }
                    }
                });
            }
        });
        ui.add_space(theme::S2);
        if theme::button(ui, "Reset all").clicked() {
            for action in &ACTIONS {
                self.hotkeys.map.insert(action.id.to_string(), action.defaults.to_vec());
            }
            let value = self.hotkeys.to_value();
            self.set("appHotkeys", value);
        }
    }

    /// The folders of the "Your folders" site (Sites & accounts).
    fn your_folders(&mut self, ui: &mut egui::Ui) {
        let list = |app: &App, key: &str| -> Vec<String> { app.store.get(key).and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|v| v.as_str().map(String::from)).collect() };
        let (mut folders, mut off) = (list(self, "localFolders"), list(self, "localFoldersOff"));
        let mut remove = None;
        theme::group(ui, "Your folders (searched when the \"Your folders\" site is on)", |ui| {
            for (i, folder) in folders.iter().enumerate() {
                theme::row(ui, folder.as_str(), |ui| {
                    if theme::icon_button(ui, icon::CLOSE, "Remove", false).clicked() {
                        remove = Some(i);
                    }
                    let mut on = !off.contains(folder);
                    if theme::toggle(ui, &mut on).changed() {
                        if on {
                            off.retain(|f| f != folder);
                        } else {
                            off.push(folder.clone());
                        }
                        self.set("localFoldersOff", json!(off));
                    }
                });
            }
            theme::row(ui, "", |ui| {
                if theme::button(ui, "Add folder…").clicked() {
                    if let Some(path) = self.pick_folder("Choose a folder with images and videos") {
                        if !folders.contains(&path) {
                            folders.push(path);
                            self.set("localFolders", json!(folders));
                        }
                    }
                }
            });
        });
        if let Some(i) = remove {
            folders.remove(i);
            self.set("localFolders", json!(folders));
        }
    }

    fn tab_storage(&mut self, ui: &mut egui::Ui) {
        ui.heading("Downloads & storage");
        let current = self.text("downloadFolder");
        theme::group(ui, "Download folder", |ui| {
            theme::row(ui, if current.is_empty() { "Downloads/MSG (default)" } else { current.as_str() }, |ui| {
                if theme::button(ui, "Default").clicked() {
                    self.set("downloadFolder", json!(""));
                    self.settings_changed();
                }
                if theme::button(ui, "Choose…").clicked() {
                    if let Some(path) = self.pick_folder("Choose the download folder") {
                        self.set("downloadFolder", json!(path));
                        self.settings_changed();
                    }
                }
            });
        });
        theme::group(ui, "Backups", |ui| self.backup_rows(ui));
        theme::group(ui, "Offline copies (in the background, into the download folder)", |ui| {
            if self.check(ui, "autoDownloadFavorites", "Download every favorite") {
                self.settings_changed();
            }
            if self.check(ui, "autoDownloadPools", "Download every saved pool (needs e621)") {
                self.settings_changed();
            }
            if self.check(ui, "useLocalCopies", "Use downloaded copies when they are on the disk") {
                self.refresh_copies();
            }
            if self.check(ui, "offlineMode", "Offline mode: nothing from the internet, only your folders and the downloads") {
                self.settings_changed();
            }
        });
        theme::group(ui, "Picture cache", |ui| {
            let mut mb = self.number("diskCacheMB");
            let hover = "Pictures from the sites are kept on the disk and open at once the next time. The oldest go when MSG starts, if there are more. 0 = nothing is kept.";
            if theme::row(ui, "Pictures kept on disk between starts (MB)", |ui| ui.add(egui::DragValue::new(&mut mb).range(0.0..=100000.0).speed(10.0)).on_hover_text(hover).changed()) {
                self.set("diskCacheMB", json!(mb.round()));
            }
            let mut days = self.number("diskCacheDays");
            let hover = "A kept picture that hasn't been shown for this many days goes when MSG starts. 0 = no time limit.";
            ui.add_enabled_ui(mb >= 1.0, |ui| {
                if theme::row(ui, "Keep unused pictures for (days)", |ui| ui.add(egui::DragValue::new(&mut days).range(0.0..=3650.0)).on_hover_text(hover).changed()) {
                    self.set("diskCacheDays", json!(days.round()));
                }
            });
        });
    }

    fn tab_favorites(&mut self, ui: &mut egui::Ui) {
        ui.heading("Favorites");
        theme::group(ui, "Your favorites", |ui| {
            theme::row(ui, format!("{} favorites", self.fav.items.len()), |ui| {
                if theme::button(ui, "Import").on_hover_text("From e621, Derpibooru and Gelbooru, with the details under Sites & accounts. Already-added items are skipped.").clicked() {
                    super::favorites::import(&self.engine, self.tx.clone());
                }
            });
            if !self.progress.is_empty() {
                ui.label(RichText::new(&self.progress).weak());
            }
            self.check(ui, "syncE621Favorites", "Also fave and unfave on e621 (needs the e621 username and API key)");
            theme::row(ui, "Download all favorites being shown", |ui| {
                if theme::button(ui, "Stop").clicked() {
                    self.downloader.cancel_bulk();
                }
                if theme::button(ui, "Download").clicked() {
                    let urls: Vec<(String, String)> = self.fav.view.iter().filter(|s| super::net::web_url(&s.file_url).is_some()).map(|s| (s.file_url.clone(), s.tags.clone())).collect();
                    self.downloader.download_many(urls, "MSG/favorites");
                }
            });
        });
        // Beta (86).
        if self.flag("betaDeleted") {
            let ids: Vec<String> = self.fav.items.iter().filter(|s| s.site_id == "E621").map(|s| super::slide::id_text(&s.id)).collect();
            let deleted = self.fav.items.iter().filter(|s| s.deleted).count();
            let busy = !self.progress.is_empty();
            theme::group(ui, "Deleted on the site", |ui| {
                theme::row(ui, format!("{deleted} of the favorites are marked deleted"), |ui| {
                    if ui.add_enabled_ui(!busy && !ids.is_empty(), |ui| theme::button(ui, "Check e621")).inner.clicked() {
                        super::favorites::check_deleted(&self.engine, self.tx.clone(), ids);
                    }
                });
            });
            theme::note(ui, "Asks e621 which of your e621 favorites it has deleted since (100 a request, about half a minute for 3000). They stay favorites, marked in the favorites, and the site menu there shows them alone; an offline copy shows if there is one.");
        }
        if self.flag("betaCollections") {
            self.collections_group(ui);
        }
        if self.flag("betaStats") {
            self.favorite_stats(ui);
        }
    }

    /// Beta (82): the collections, a new one and taking one away (its posts stay favorites).
    fn collections_group(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        theme::group(ui, "Collections", |ui| {
            for (name, posts) in self.collections() {
                theme::row(ui, format!("{name}  ·  {} posts", posts.len()), |ui| {
                    if theme::icon_button(ui, icon::CLOSE, "Remove the collection (its posts stay favorites)", false).clicked() {
                        remove = Some(name.clone());
                    }
                });
            }
            let mut add = false;
            theme::row(ui, "", |ui| {
                add = theme::button(ui, "Add").clicked();
                let edit = ui.add(egui::TextEdit::singleline(&mut self.collection_box).hint_text("New collection").desired_width(220.0));
                add |= edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
            if add {
                let name = std::mem::take(&mut self.collection_box);
                self.new_collection(&name);
            }
        });
        theme::note(ui, "A collection is a list of your favorites; a post can be in many. Put the post on the screen in one from the side panel's Collections, and show one with the menu on the favorites' page.");
        if let Some(name) = remove {
            self.remove_collection(&name);
        }
    }

    /// Beta (124): the favorites in numbers: the last months, and the commonest names, each showing its favorites.
    fn favorite_stats(&mut self, ui: &mut egui::Ui) {
        let count = self.fav.items.len();
        if self.stats.as_ref().is_none_or(|(n, _)| *n != count) {
            self.stats = Some((count, std::sync::Arc::new(super::favorites::stats(&self.fav.items, chrono::Local::now().date_naive()))));
        }
        let Some((_, stats)) = self.stats.clone() else { return };
        let t = tok(ui.ctx());
        let mut show = None;
        theme::group(ui, "Your favorites in numbers", |ui| {
            theme::row(ui, format!("{} favorites, {} of them posted this year", stats.total, stats.this_year), |_| {});
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 96.0), egui::Sense::hover());
            let (most, step) = (stats.months.iter().map(|m| m.1).max().unwrap_or(0).max(1), rect.width() / 12.0);
            for (i, (month, n)) in stats.months.iter().enumerate() {
                let x = rect.left() + i as f32 * step + step / 2.0;
                let (floor, height) = (rect.top() + 72.0, 56.0 * *n as f32 / most as f32);
                let bar = egui::Rect::from_min_max(egui::pos2(x - step * 0.3, floor - height), egui::pos2(x + step * 0.3, floor));
                ui.painter().rect_filled(bar, 3.0, t.accent);
                ui.painter().text(egui::pos2(x, floor + 4.0), egui::Align2::CENTER_TOP, *month, egui::FontId::proportional(11.0), t.muted);
                if *n > 0 {
                    ui.painter().text(egui::pos2(x, floor - height - 2.0), egui::Align2::CENTER_BOTTOM, n.to_string(), egui::FontId::proportional(11.0), t.text2);
                }
            }
            for (title, names) in &stats.top {
                ui.label(RichText::new(*title).font(theme::semibold(12.5)).color(t.text2));
                ui.horizontal_wrapped(|ui| {
                    for (name, n) in names {
                        if theme::chip(ui, &format!("{}  {n}", name.replace('_', " ")), false).clicked() {
                            show = Some(name.clone());
                        }
                    }
                });
                ui.add_space(theme::S2);
            }
        });
        theme::note(ui, "By the day each post was made, as the favorites don't keep the day they were faved. A name shows those favorites.");
        if let Some(tag) = show {
            self.fav_filter_box = tag;
            self.apply_favorite_filter();
            self.open_favorites(true);
        }
    }

    /// The searches behind keys 1–0, which the front page shows as cards (Search).
    fn saved_searches(&mut self, ui: &mut egui::Ui) {
        let mut quick: Vec<Value> = self.store.get("quickSearches").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        while quick.len() < 10 {
            quick.push(json!({"sites": [], "tags": ""}));
        }
        let mut changed = false;
        theme::group(ui, "Saved searches (keys 1–0)", |ui| {
            for (n, entry) in quick.iter_mut().enumerate() {
                theme::row(ui, format!("{}", (n + 1) % 10), |ui| {
                    let mut tags = entry["tags"].as_str().unwrap_or("").to_string();
                    if ui.add(egui::TextEdit::singleline(&mut tags).desired_width(340.0).hint_text("tags")).changed() {
                        entry["tags"] = json!(tags);
                        changed = true;
                    }
                    let mut ids: Vec<String> = entry["sites"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
                    let shine = ui.menu_button(format!("Sites ({})", ids.len()), |ui| {
                        for site in self.sites_shown() {
                            let mut on = ids.iter().any(|i| i == site.id());
                            if ui.checkbox(&mut on, site.name()).changed() {
                                ids.retain(|i| i != site.id());
                                if on {
                                    ids.push(site.id().to_string());
                                }
                                entry["sites"] = json!(ids);
                                changed = true;
                            }
                        }
                    });
                    theme::shine(ui, &shine.response);
                });
            }
        });
        if changed {
            self.set("quickSearches", Value::Array(quick));
        }
        theme::note(ui, "A key selects the sites and searches for the tags (or for what is in the box when the tags are empty).");
    }

    fn tab_beta(&mut self, ui: &mut egui::Ui) {
        ui.heading("Beta");
        theme::note(ui, "Features being tried out. Each one is off until you turn it on, and any of them may change or go away before a release.");
        theme::group(ui, "Updates", |ui| {
            self.check(ui, "betaUpdates", "Install betas too: MSG updates itself to the newest beta or release");
        });
        if self.flag("betaUpdates") && !self.flag("autoUpdate") {
            theme::note(ui, "Updates are off (Settings › About), so nothing is installed.");
        }
        let mut groups: Vec<&str> = BETA.iter().map(|b| b.0).collect();
        groups.dedup();
        for group in groups {
            theme::group(ui, group, |ui| {
                for (_, key, label) in BETA.iter().filter(|b| b.0 == group) {
                    let changed = self.check(ui, key, label);
                    self.beta_extra(ui, key, changed);
                }
            });
        }
    }

    /// What some beta switches bring with them, under the switch while it is on.
    fn beta_extra(&mut self, ui: &mut egui::Ui, key: &str, changed: bool) {
        let on = self.flag(key);
        let pick = |app: &mut App, ui: &mut egui::Ui, label: &str, setting: &str, options: &[(&str, &str)], none: usize| {
            let now = app.text(setting);
            let chosen = options.iter().position(|o| o.0 == now).unwrap_or(none);
            let names: Vec<&str> = options.iter().map(|o| o.1).collect();
            if let Some(n) = theme::row(ui, label, |ui| theme::choice(ui, &names, chosen)) {
                app.set(setting, json!(options[n].0));
            }
        };
        match key {
            // Beta (130): turned on again, a closed window opens again (and goes to the other screen).
            "betaSecondScreen" if changed => self.second = Default::default(),
            // Beta (131): turned on, MSG listens for PuryFi and every picture is loaded again through it; turned
            // off, they are loaded again as they are.
            "betaPuryfi" => {
                use super::puryfi::Status;
                if changed {
                    if on {
                        super::puryfi::start(self.number("puryfiPort") as u16, self.engine.wake.clone());
                    }
                    self.media.clear();
                }
                if !on {
                    return;
                }
                let port = self.number("puryfiPort");
                let status = match super::puryfi::status() {
                    Status::Off | Status::Waiting => format!("Waiting for PuryFi. In its options › Plugins › Register new plugin, choose WebSocket and give ws://localhost:{port}."),
                    Status::Asking(v) => format!("PuryFi {v} is connected: let MSG process media in its Plugins."),
                    Status::Ready(v) => format!("Censoring with PuryFi {v}."),
                    Status::Failed(e) => format!("MSG can't listen for PuryFi ({e}): choose another port and start MSG again."),
                };
                ui.label(RichText::new(status).strong());
                let mut number = port;
                if theme::row(ui, "Port (takes effect when MSG is started again)", |ui| ui.add(egui::DragValue::new(&mut number).range(1024.0..=65535.0)).changed()) {
                    self.set("puryfiPort", json!(number.round()));
                }
                theme::note(ui, "Needs PuryFi 0.8.6 or newer in your browser. MSG sends each picture it shows to PuryFi there and shows it as PuryFi gives it back: until then a picture waits, gifs stand still, and videos aren't shown.");
            }
            // Beta (32): Fade when nothing is chosen; (33) Mixed.
            "betaTransitions" if on => pick(self, ui, "Transition", "transition", &super::app::TRANSITIONS, 0),
            "betaKenBurns" if on => pick(self, ui, "Movement", "kenBurns", &super::app::KEN_BURNS, 3),
            "betaFitModes" if on => pick(self, ui, "Fit", "fitMode", &super::app::FIT_MODES, 0),
            "betaDataSaver" if on => pick(self, ui, "e621 videos", "dataSaverVideo", &[("720p", "720p"), ("480p", "480p")], 0),
            // Beta (122): a copy of this exe as MSG.scr, which Windows's right-click Install takes as the screensaver.
            "betaScreensaver" if on => {
                theme::row(ui, "MSG.scr in MSG's local folder", |ui| {
                    if theme::button(ui, "Make").clicked() {
                        let target = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("MSG").join("MSG.scr");
                        let made = std::env::current_exe().and_then(|exe| std::fs::create_dir_all(target.parent().unwrap_or(&target)).and_then(|_| std::fs::copy(exe, &target)));
                        match made {
                            Ok(_) => {
                                use std::os::windows::process::CommandExt;
                                let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", target.display())).spawn();
                            }
                            Err(e) => self.notice(format!("MSG.scr couldn't be made ({e}).")),
                        }
                    }
                });
                theme::note(ui, "Right-click MSG.scr and choose Install. It shows your favorites in a random order (without any, the front page), and a key, a click or a move of the mouse ends it. Make it again after an update.");
            }
            // Beta (91).
            "betaSpeedLimit" if on => {
                let mut kb = self.number("downloadLimitKB");
                if theme::row(ui, "At most (KB/s)", |ui| ui.add(egui::DragValue::new(&mut kb).range(16.0..=1_000_000.0).speed(16.0)).changed()) {
                    self.set("downloadLimitKB", json!(kb.round()));
                }
            }
            // Beta (55, 56).
            "betaSeen" if on => {
                self.check(ui, "hideSeen", "Leave out what has been looked at already (searches and the front page)");
                theme::row(ui, "What has been looked at (on this computer only, not in backups)", |ui| {
                    if theme::button(ui, "Forget").clicked() {
                        self.viewed.clear();
                        self.viewed.save();
                    }
                });
            }
            // Beta (87): in the download folder's "downloads".
            "betaNameTemplate" if on => {
                let mut text = self.text("downloadTemplate");
                let edit = egui::TextEdit::singleline(&mut text).hint_text(super::downloads::DEFAULT_TEMPLATE).desired_width(280.0);
                if theme::row(ui, "Template", |ui| ui.add(edit).changed()) {
                    self.set("downloadTemplate", json!(text));
                }
                theme::note(ui, "Words: {artist} {site} {id} {md5} {name} (the file's own) {ext} {date} {pool}. A / makes a folder.");
            }
            // Beta (123): turned on, or a new interval, starts the turning again (0 stops it).
            "betaWallpaper" => {
                if changed && on {
                    super::media::rotate_wallpaper(self.engine.clone());
                }
                if !on {
                    return;
                }
                let mut minutes = self.number("wallpaperMinutes");
                if theme::row(ui, "A random favorite as the wallpaper every (minutes, 0 = never)", |ui| ui.add(egui::DragValue::new(&mut minutes).range(0.0..=1440.0)).changed()) {
                    self.set("wallpaperMinutes", json!(minutes.round()));
                    super::media::rotate_wallpaper(self.engine.clone());
                }
                theme::note(ui, "While MSG runs. The picture is kept in MSG's local folder (wallpaper-a or -b), as Windows needs a file; a gif gives its first frame.");
            }
            // Beta (16, 17): what is followed on e621, brought in on a click; Follow may subscribe there too.
            "betaE621Follows" if on => {
                theme::row(ui, "Your e621 tag subscriptions and saved searches into the reading list (on e621)", |ui| {
                    if theme::button(ui, "Bring in").clicked() {
                        if self.store.string("e621Login").is_some() && self.store.string("e621ApiKey").is_some() {
                            super::session::e621_follows(&self.engine, self.tx.clone());
                        } else {
                            self.notice("Your e621 username and API key are needed (Settings › Sites & accounts).");
                        }
                    }
                });
                self.check(ui, "e621SubscribeOnFollow", "Follow subscribes to a tag on e621 too, and stopping it unsubscribes");
            }
            // Beta (23): the icon and the background reading start and stop with the switch.
            "betaTray" => {
                if changed {
                    if on {
                        self.start_tray();
                    } else {
                        super::tray::stop();
                    }
                }
                if !on {
                    return;
                }
                let mut minutes = self.number("notifyMinutes");
                if theme::row(ui, "Look for new posts every (minutes)", |ui| ui.add(egui::DragValue::new(&mut minutes).range(5.0..=1440.0)).changed()) {
                    self.set("notifyMinutes", json!(minutes.round()));
                }
                theme::row(ui, "The reading list now", |ui| {
                    if theme::button(ui, "Look now").clicked() {
                        self.check_new_posts();
                    }
                });
                theme::note(ui, "While MSG runs, the reading list is read in the background; posts newer than the newest one seen before are told in a notification, unless MSG is in front. A click on it shows the reading list. Closing the window still closes MSG.");
            }
            // Beta (98): the sites added, and a new one by its address and engine.
            "betaCustomSites" if on => {
                use super::sites::{custom_address, set_custom, ENGINES};
                let mut list: Vec<Value> = self.store.get("customSites").and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let mut changed = false;
                let mut gone = None;
                for (n, entry) in list.iter().enumerate() {
                    let engine = ENGINES.iter().find(|e| Some(e.1) == entry["engine"].as_str()).map_or("?", |e| e.2);
                    let address = entry["url"].as_str().unwrap_or("");
                    if theme::row(ui, format!("{address} ({engine})"), |ui| theme::button(ui, "Remove").clicked()) {
                        gone = Some(n);
                    }
                }
                if let Some(n) = gone {
                    list.remove(n);
                    changed = true;
                }
                let id = egui::Id::new("new custom site");
                let (mut address, mut engine): (String, usize) = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
                let names: Vec<&str> = ENGINES.iter().map(|e| e.2).collect();
                if let Some(n) = theme::row(ui, "Engine of a new site", |ui| theme::choice(ui, &names, engine)) {
                    engine = n;
                }
                let new_key = custom_address(&address).map(|(_, key)| key);
                let taken = |key: &str| list.iter().any(|e| e["url"].as_str().and_then(custom_address).is_some_and(|(_, k)| k == key));
                let ready = new_key.as_deref().is_some_and(|key| !taken(key));
                let add = theme::row(ui, "Its address", |ui| {
                    let add = ui.add_enabled_ui(ready, |ui| theme::button(ui, "Add")).inner.clicked();
                    let field = ui.add(egui::TextEdit::singleline(&mut address).hint_text("https://booru.example.org").desired_width(260.0));
                    add || (ready && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                });
                if add {
                    list.push(json!({"url": address.trim(), "engine": ENGINES[engine].1}));
                    address.clear();
                    changed = true;
                }
                ui.ctx().data_mut(|d| d.insert_temp(id, (address, engine)));
                if changed {
                    set_custom(&list);
                    self.set("customSites", Value::Array(list));
                }
                theme::note(ui, "A site added is in the Sites menu with the others, to tick. Danbooru 2, Moebooru (like Konachan), Gelbooru 0.2 (most index.php?page=post sites), Philomena (like Derpibooru) and Shimmie (with its Danbooru API; it tells no ratings, so the rating filter lets its posts through). No accounts: your keys go only to their own sites. Not on Hottest.");
            }
            // Beta (113): the controller is read only while this is on.
            "betaGamepad" => {
                if changed {
                    if on {
                        super::gamepad::start(self.engine.wake.clone());
                    } else {
                        super::gamepad::stop();
                    }
                }
                if on {
                    theme::note(ui, "A play / pause (and starts the slideshow on a mosaic), B back, X fave, Y tags, ◀ ▶ or LB RB or the left stick to a side: previous and next, ▲ ▼: 10 back or forward, Start: fullscreen, View: the front page, the left stick pressed: sound off and on. Only while MSG's window has the focus.");
                }
            }
            // Beta (115): the PIN is kept only as a salted hash (store::SECRETS: out of backups, sealed with the keys).
            "betaPinLock" if on => {
                let set = !self.text("pinLock").is_empty();
                let id = egui::Id::new("new pin");
                let mut pin: String = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
                let label = if set { "A PIN is set; a new one takes its place" } else { "PIN (at least 4 characters)" };
                theme::row(ui, label, |ui| {
                    if set && theme::button(ui, "Remove").clicked() {
                        self.set("pinLock", json!(""));
                    }
                    if ui.add_enabled_ui(pin.chars().count() >= 4, |ui| theme::button(ui, "Set")).inner.clicked() {
                        self.set("pinLock", json!(super::secret::pin_hash(&pin)));
                        pin.clear();
                        self.notice("PIN set: MSG asks for it the next time it starts.");
                    }
                    ui.add(egui::TextEdit::singleline(&mut pin).password(true).desired_width(140.0));
                });
                ui.ctx().data_mut(|d| d.insert_temp(id, pin));
                theme::note(ui, "It keeps others from opening MSG on this computer; it doesn't encrypt your favorites or settings. A forgotten PIN: turn this off in settings.json (betaPinLock) or remove pinLock there. With the lock, the screensaver shows nothing.");
            }
            // Beta (103).
            "betaProxy" if on => {
                let mut text = self.text("proxyUrl");
                let edit = egui::TextEdit::singleline(&mut text).hint_text("http://127.0.0.1:8118").desired_width(280.0);
                if theme::row(ui, "Proxy", |ui| ui.add(edit).changed()) {
                    self.set("proxyUrl", json!(text));
                }
                theme::note(ui, "An address like http://host:port (SOCKS isn't supported). It takes effect when MSG is started again.");
            }
            // Beta (104).
            "betaMirrors" if on => {
                let mut text = self.text("siteMirrors");
                let edit = egui::TextEdit::multiline(&mut text).hint_text("e621.net = e621.example.org").desired_width(f32::INFINITY).desired_rows(3);
                if ui.add(edit).changed() {
                    self.set("siteMirrors", json!(text));
                }
                theme::note(ui, "One a line: the site's address = the other one. The picture hosts have addresses of their own (like static1.e621.net). Your e621 login isn't sent to another address.");
            }
            _ => {}
        }
    }

    fn tab_about(&mut self, ui: &mut egui::Ui) {
        let (logo, _) = ui.allocate_exact_size(Vec2::new(240.0, 160.0), egui::Sense::hover());
        logo::paint(ui.painter(), logo, logo::angle(ui.ctx(), self.flag("spinLogo"), true), tok(ui.ctx()));
        ui.heading(format!("MSG {}", env!("CARGO_PKG_VERSION")));
        theme::group(ui, "", |ui| {
            ui.add_space(theme::S2);
            ui.label("A desktop slideshow for booru sites, based on Chirmaya's BooruSlideshow 10.6.");
            ui.hyperlink_to("Source", "https://github.com/290asd/MSG");
            ui.add_space(theme::S2);
        });
        theme::group(ui, "Updates", |ui| {
            self.check(ui, "autoUpdate", "Install new versions when MSG starts");
            theme::note(ui, "From the releases on GitHub, checked against their SHA-256. The new version starts the next time you open MSG.");
        });
        theme::group(ui, "Licenses", |ui| {
            ui.add_space(theme::S2);
            ui.label("Original license (Chirmaya): open license to copy/modify as long as it is not published under the name \"Booru Slideshow\".");
            ui.label("Libraries: egui/eframe (MIT or Apache-2.0), image, reqwest, tokio and others under MIT or Apache-2.0.");
            ui.label("Fonts: Inter (SIL Open Font License 1.1), Lucide icons (ISC).");
            ui.add_space(theme::S2);
        });
    }

    pub fn save_pool(&mut self, id: u64, name: String, count: usize, cover: String) {
        super::session::save_pool(&self.store, id, &name, count, &cover);
        self.notice(format!("Saved the pool “{name}”."));
        self.settings_changed();
    }

    /// The pools page's part of the top bar, right to left (see top_bar).
    pub fn pools_bar(&mut self, ui: &mut egui::Ui) {
        if theme::button(ui, "◀ Back").clicked() {
            self.go_back();
        }
        // Beta (94): e621's pools instead of the saved ones.
        self.browse_pools &= self.flag("betaBrowsePools");
        if self.flag("betaBrowsePools") {
            let label = if self.browse_pools { "Saved pools" } else { "Browse e621" };
            if theme::button(ui, label).clicked() {
                self.browse_pools = !self.browse_pools;
            }
        }
        if self.browse_pools {
            let kind = self.text("poolsCategory");
            let names = [("", "Series and collections"), ("series", "Series"), ("collection", "Collections")];
            let label = names.iter().find(|(v, _)| *v == kind).map_or(names[0].1, |(_, n)| *n);
            let shine = egui::ComboBox::from_id_salt("poolkind").selected_text(label).show_ui(ui, |ui| {
                for (value, name) in names {
                    if ui.selectable_label(label == name, name).clicked() {
                        self.set("poolsCategory", json!(value));
                    }
                }
            });
            theme::shine(ui, &shine.response);
            ui.add(egui::TextEdit::singleline(&mut self.pool_filter).hint_text("Pool name on e621…").desired_width(f32::INFINITY));
            return;
        }
        // One e621 job at a time (the favorites import's progress shows here too).
        let busy = !self.progress.is_empty();
        let find = ui.add_enabled(!busy, egui::Button::new("Find pools in favorites")).on_hover_text("Adds the e621 pools that your e621 favorites are in.");
        theme::shine(ui, &find);
        if find.clicked() {
            let favorites = self.fav.items.iter().filter(|s| s.site_id == "E621").map(|s| super::slide::id_text(&s.id)).collect();
            let saved = self.store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|p| p["id"].as_u64()).collect();
            super::session::find_pools(&self.engine, self.tx.clone(), favorites, saved);
        }
        let sort = self.text("poolsSort");
        let names = [("added", "Recently added"), ("name", "Name"), ("pages", "Most pages")];
        let label = names.iter().find(|(v, _)| *v == sort).map_or("Recently added", |(_, n)| *n);
        let shine = egui::ComboBox::from_id_salt("poolsort").selected_text(label).show_ui(ui, |ui| {
            for (value, name) in names {
                if ui.selectable_label(label == name, name).clicked() {
                    self.set("poolsSort", json!(value));
                }
            }
        });
        theme::shine(ui, &shine.response);
        if busy {
            ui.label(RichText::new(&self.progress).weak());
        }
        ui.add(egui::TextEdit::singleline(&mut self.pool_filter).hint_text("Filter pools by name…").desired_width(f32::INFINITY));
    }

    /// The saved pools as covers that fill the window. Only the rows on the screen are drawn (and their covers
    /// loaded). A click opens the pool, × (on hover) removes it.
    pub fn pools_page(&mut self, ui: &mut egui::Ui) {
        let words: Vec<String> = self.pool_filter.to_lowercase().split_whitespace().map(String::from).collect();
        let mut pools = super::session::saved_pools(&self.store);
        // Beta (83): the user's e621 sets after the pools, asked for once a run.
        let login = self.text("e621Login");
        if self.flag("betaE621Sets") && !login.trim().is_empty() {
            match &self.e621_sets {
                Some(sets) => pools.extend(sets.iter().cloned()),
                None => {
                    self.e621_sets = Some(vec![]);
                    super::session::e621_sets(&self.engine, self.tx.clone(), login.trim().to_string());
                }
            }
        }
        pools.retain(|p| {
            let name = p["name"].as_str().unwrap_or("").to_lowercase();
            words.iter().all(|w| name.contains(w.as_str()))
        });
        // Beta (94): e621 looks for the name; asked when the words have stood still for 0.4 s.
        let (browse, mut waiting) = (self.browse_pools, false);
        if browse {
            let query = super::session::browse_query(&self.pool_filter, &self.text("poolsCategory"));
            let (now, typed) = (ui.input(|i| i.time), egui::Id::new("pools browse typed"));
            let (seen, since) = ui.data(|d| d.get_temp::<(String, f64)>(typed)).unwrap_or_default();
            if seen != query {
                ui.data_mut(|d| d.insert_temp(typed, (query.clone(), now)));
            }
            if query != self.browse_asked {
                if self.browse_asked.is_empty() || (seen == query && now - since >= 0.4) {
                    self.browse_asked = query.clone();
                    super::session::e621_pools(&self.engine, self.tx.clone(), query.clone());
                } else {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
                }
            }
            waiting = self.browsed.0 != query;
            pools = if waiting { vec![] } else { self.browsed.1.clone() };
        }
        // Beta (31): how many pages they have now, once a run (at the start, or when the switch is turned on later).
        if self.flag("betaPoolPages") {
            self.ask_pool_counts();
        }
        let rect = ui.available_rect_before_wrap();
        if pools.is_empty() {
            let text = if browse {
                if waiting { "Looking on e621…" } else { "No pools on e621 match." }
            } else if words.is_empty() { "No saved pools. Search pool:<number> (or paste a pool link) and press ☆ Save pool, or use Find pools in favorites." } else { "No pools match." };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(16.0), egui::Color32::GRAY);
            return;
        }
        // The scroll bar's room is left out; the columns are centred.
        let width = rect.width() - 16.0;
        let columns = ((width + POOL_GAP) / (POOL_TILE.x + POOL_GAP)).floor().max(1.0) as usize;
        let margin = ((width + POOL_GAP - columns as f32 * (POOL_TILE.x + POOL_GAP)) / 2.0).max(0.0);
        let (mut go, mut remove, mut ask) = (None, None, vec![]);
        let (place, mut from_start) = (self.flag("betaPoolPlace"), false);
        ui.spacing_mut().item_spacing = Vec2::splat(POOL_GAP);
        egui::ScrollArea::vertical().id_salt("pools").auto_shrink(false).show_rows(ui, POOL_TILE.y, pools.len().div_ceil(columns), |ui, rows| {
            for row in pools.chunks(columns).skip(rows.start).take(rows.len()) {
                ui.horizontal(|ui| {
                    ui.add_space(margin);
                    for pool in row {
                        let id = pool["id"].as_u64().unwrap_or(0);
                        let name = pool["name"].as_str().unwrap_or("?");
                        // Beta (83): an e621 set, its cover the first post of its search (as a saved search's).
                        let set = pool["set"] == true;
                        // Beta (94): a pool browsed on e621, its cover found the same way.
                        let remote = set || pool["browse"] == true;
                        let (tile, response) = ui.allocate_exact_size(POOL_TILE, egui::Sense::click());
                        let cover_rect = egui::Rect::from_min_size(tile.min, Vec2::new(POOL_TILE.x, POOL_COVER));
                        let hovered = ui.rect_contains_pointer(tile);
                        ui.painter().rect_filled(cover_rect, 6.0, ui.visuals().extreme_bg_color);
                        let cover = if remote {
                            let search = format!("{}:{id}", if set { "set" } else { "pool" });
                            let key = format!("E621|{search}");
                            if !self.flag("offlineMode") && self.covers_asked.insert(key.clone()) {
                                ask.push((key.clone(), search));
                            }
                            self.covers.get(&key).map_or(String::new(), |s| s.preview_file_url.clone())
                        } else {
                            super::downloads::display_url(&self.copies, pool["cover"].as_str().unwrap_or(""))
                        };
                        self.media.request(&self.engine, &cover);
                        if let Some(State::Ready(p)) = self.media.get(&cover) {
                            super::app::paint_fit(ui, cover_rect, &p.frames[0].texture, p.size, 1.0, 6.0);
                        }
                        if hovered {
                            ui.painter().rect_stroke(cover_rect, 6.0, egui::Stroke::new(2.0, ui.visuals().selection.bg_fill), egui::StrokeKind::Outside);
                        }
                        // The name on two rows at most, the page count under it.
                        let mut job = egui::text::LayoutJob::simple(name.to_string(), egui::FontId::proportional(13.0), ui.visuals().strong_text_color(), POOL_TILE.x);
                        job.wrap.max_rows = 2;
                        let galley = ui.painter().layout_job(job);
                        ui.painter().galley(egui::pos2(tile.left(), cover_rect.bottom() + 6.0), galley, ui.visuals().text_color());
                        let count = pool["count"].as_u64().unwrap_or(0);
                        // Beta (93): where it was left, and how far that is.
                        let read = pool["readPage"].as_u64().filter(|_| place && !set);
                        let pages = match read {
                            _ if set => format!("e621 set · {count} posts"),
                            Some(page) => format!("Page {page} of {count}"),
                            None => format!("{count} pages"),
                        };
                        if let Some(page) = read.filter(|_| count > 0) {
                            let k = (page as f32 / count as f32).clamp(0.0, 1.0);
                            let bar = egui::Rect::from_min_size(egui::pos2(cover_rect.left(), cover_rect.bottom() - 4.0), Vec2::new(POOL_TILE.x * k, 4.0));
                            ui.painter().rect_filled(bar, 2.0, tok(ui.ctx()).accent);
                        }
                        ui.painter().text(tile.left_bottom(), egui::Align2::LEFT_BOTTOM, pages, egui::FontId::proportional(12.0), egui::Color32::GRAY);
                        // Beta (31): pages that came after it was saved or last opened.
                        let new = if remote { 0 } else { self.pool_counts.get(&id).map_or(0, |now| now.saturating_sub(count as usize)) };
                        if new > 0 {
                            let text = format!("+{new}");
                            let width = 14.0 + 7.5 * text.len() as f32;
                            let at = egui::Rect::from_min_size(cover_rect.min + Vec2::splat(6.0), Vec2::new(width, 22.0));
                            ui.painter().rect_filled(at, theme::RADIUS_S, tok(ui.ctx()).accent);
                            ui.painter().text(at.center(), egui::Align2::CENTER_CENTER, text, theme::semibold(12.5), egui::Color32::BLACK);
                        }
                        if hovered && !remote {
                            let corner = egui::Rect::from_min_size(egui::pos2(cover_rect.right() - 30.0, cover_rect.top() + 6.0), Vec2::splat(24.0));
                            if ui.put(corner, egui::Button::new("×")).on_hover_text("Remove from the saved pools").clicked() {
                                remove = Some(id);
                            }
                        }
                        let hover = if read.is_some() { format!("{name}\nShift+click: from the first page") } else { name.to_string() };
                        if response.on_hover_text(hover).clicked() {
                            go = Some((id, set));
                            from_start = ui.input(|i| i.modifiers.shift);
                        }
                    }
                });
            }
        });
        for (key, search) in ask {
            let (engine, tx) = (self.engine.clone(), self.tx.clone());
            self.engine.rt.spawn(async move {
                if let Some(slide) = super::session::first_slide(&engine, vec![Site::E621], &search).await {
                    let _ = tx.send(super::session::Msg::Cover { key, slide: Box::new(slide) });
                    engine.wake();
                }
            });
        }
        if let Some((id, true)) = go {
            self.start_search_on(&format!("set:{id}"), Some(Site::E621));
            return;
        }
        let go = go.map(|(id, _)| id);
        if let Some(id) = remove {
            let mut all: Vec<Value> = self.store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
            all.retain(|p| p["id"].as_u64() != Some(id));
            self.set("savedPools", Value::Array(all));
        }
        if let Some(id) = go {
            self.open_saved_pool(id, from_start);
        }
    }

    /// A saved pool's cover clicked: its new pages are seen (beta 31), and it opens at its place (beta 93) unless
    /// `from_start`.
    pub fn open_saved_pool(&mut self, id: u64, from_start: bool) {
        let place = self.flag("betaPoolPlace");
        // Beta (31): its new pages are seen now.
        if let Some(now) = self.pool_counts.get(&id).copied() {
            let mut all: Vec<Value> = self.store.get("savedPools").and_then(|v| v.as_array().cloned()).unwrap_or_default();
            for pool in all.iter_mut().filter(|p| p["id"].as_u64() == Some(id)) {
                pool["count"] = json!(now);
            }
            self.set("savedPools", Value::Array(all));
        }
        // Beta (93): on at the page read last.
        let read = super::session::saved_pools(&self.store).into_iter().find(|p| p["id"].as_u64() == Some(id)).map(|p| p["read"].clone());
        self.start_search(&format!("pool:{id}"));
        self.resume_pool = read.filter(|r| place && !from_start && !r.is_null()).map(|r| (id, r));
    }

    /// The mosaic's part of the top bar, right to left (see top_bar); the search or favorites bar comes after it.
    /// What the reading list follows, and stopping it (Settings → Home).
    fn following(&mut self, ui: &mut egui::Ui) {
        let mut list = super::session::following(&self.store);
        let (total, tools) = (list.len(), self.flag("betaFollowTools"));
        // Beta (19): a word to find and the order.
        let az = self.text("followingSort") == "az";
        if tools {
            let find = self.follow_find.trim().to_lowercase().replace(' ', "_");
            list.retain(|(tags, _, _)| tags.contains(&find));
            if az {
                list.sort_by(|a, b| a.0.cmp(&b.0));
            }
        }
        let (mut remove, mut pause) = (None, None);
        theme::group(ui, "Following", |ui| {
            if total == 0 {
                theme::row(ui, "Nothing followed yet. Search for an artist or tag and press Follow.", |_| {});
            } else if tools {
                theme::row(ui, format!("{total} followed"), |ui| {
                    if let Some(n) = theme::choice(ui, &["Added", "A–Z"], usize::from(az)) {
                        self.set("followingSort", json!(["added", "az"][n]));
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.follow_find).hint_text("Find…").desired_width(200.0));
                });
            }
            for (tags, sites, paused) in &list {
                let names: Vec<&str> = sites.iter().map(|s| s.name()).collect();
                let mut text = RichText::new(format!("{}  ·  {}{}", tags.replace('_', " "), names.join(", "), if *paused { "  ·  paused" } else { "" }));
                if *paused {
                    text = text.color(tok(ui.ctx()).muted);
                }
                theme::row(ui, text, |ui| {
                    if theme::icon_button(ui, icon::CLOSE, "Stop following", false).clicked() {
                        remove = Some(tags.clone());
                    }
                    // Beta (20): kept on the list but not read.
                    let tip = if *paused { "Read it again" } else { "Pause: keep it here, but don't read it" };
                    if tools && theme::icon_button(ui, if *paused { icon::PLAY } else { icon::PAUSE }, tip, false).clicked() {
                        pause = Some(tags.clone());
                    }
                });
            }
        });
        // The mosaic reads the list again when it is next opened.
        if let Some(tags) = remove {
            self.toggle_follow(&tags, None);
        }
        if let Some(tags) = pause {
            self.toggle_pause(&tags);
        }
        if self.flag("betaFollowImport") {
            self.follow_many(ui);
        }
    }

    /// Beta (18): a pasted list of artists or tags, checked on e621 when it is ticked (session::check_follows).
    fn follow_many(&mut self, ui: &mut egui::Ui) {
        let busy = !self.progress.is_empty();
        theme::group(ui, "Follow many at once", |ui| {
            ui.add_space(theme::S2);
            let hint = "Artists or tags: one a line, or separated by commas or spaces. Links (e621, Danbooru) and exported lines like name|… work too.";
            ui.add(egui::TextEdit::multiline(&mut self.follow_box).hint_text(hint).desired_width(f32::INFINITY).desired_rows(4));
            ui.add_space(theme::S2);
            let label = if busy { self.progress.clone() } else { String::new() };
            theme::row(ui, label, |ui| {
                if ui.add_enabled_ui(!busy, |ui| theme::button(ui, "Follow")).inner.clicked() {
                    self.follow_pasted();
                }
            });
        });
    }

    /// Follows the names in the box: at once, or after e621 has been asked about them. The names it didn't know are
    /// followed when Follow is pressed again with them.
    pub fn follow_pasted(&mut self) {
        let followed: Vec<String> = super::session::following(&self.store).into_iter().map(|(tags, _, _)| tags).collect();
        let names: Vec<String> = super::session::follow_names(&self.follow_box).into_iter().filter(|n| !followed.contains(n)).collect();
        let e621 = super::session::ticked_sites(&self.store).contains(&Site::E621);
        if names.is_empty() {
            self.notice("Nothing new to follow.");
        } else if !e621 || names.iter().all(|n| self.follow_unknown.contains(n)) {
            let added = self.follow_all(&names, None);
            self.notice(format!("Following {added} more."));
            (self.follow_box, self.follow_unknown) = (String::new(), vec![]);
        } else {
            super::session::check_follows(&self.engine, self.tx.clone(), names);
        }
    }

    /// Ctrl and the wheel over a mosaic: bigger or smaller pictures.
    pub fn zoom_mosaic(&mut self, ui: &egui::Ui) {
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 {
            self.set("readingThumbWidth", json!((self.number("readingThumbWidth") * zoom as f64).clamp(100.0, 600.0)));
        }
    }

    /// One picture of a mosaic: on the surface colour until it has come, then fading in.
    pub fn tile(&mut self, ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id, url: &str) -> egui::Response {
        self.tile_in(ui, rect, id, url, None)
    }

    /// `veil`: while a mosaic's first screen is still coming, how far this picture has come out (0 until all of
    /// them are here); till then it is a silhouette (see `mosaic_page`).
    fn tile_in(&mut self, ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id, url: &str, veil: Option<f32>) -> egui::Response {
        let response = ui.interact(rect, id, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let ctx = ui.ctx().clone();
        let t = tok(&ctx);
        let source = super::downloads::display_url(&self.copies, url);
        let url = super::media::thumb(&source);
        self.media.request(&self.engine, &url);
        let ready = matches!(self.media.get(&url), Some(State::Ready(_)));
        if let Some(out) = veil {
            let done = ready || matches!(self.media.get(&url), Some(State::Failed(_)));
            silhouette(ui, rect, done, 1.0 - out);
            if let Some(State::Ready(p)) = self.media.get(&url) {
                if out > 0.0 {
                    // Growing a little into its place as it comes out.
                    let shown = egui::Rect::from_center_size(rect.center(), rect.size() * (0.96 + 0.04 * out));
                    super::app::paint_fit(ui, shown, &p.frames[0].texture, p.size, out, TILE_RADIUS as f32);
                }
            }
            return response;
        }
        let shown = rect;
        let fade = ctx.animate_bool_with_time(id.with("in"), ready, theme::smooth());
        if fade < 1.0 {
            ui.painter().rect_filled(shown, TILE_RADIUS, t.surface);
        }
        if let Some(State::Ready(p)) = self.media.get(&url) {
            super::app::paint_fit(ui, shown, &p.frames[0].texture, p.size, fade, TILE_RADIUS as f32);
            // The sites say a picture's shape; of your own files it is known now.
            if super::net::web_url(&source).is_none() {
                self.ratios.entry(source).or_insert(p.size[1] as f32 / p.size[0] as f32);
            }
        }
        response
    }

    /// The posts being shown in columns that fill the window (about the chosen width each), in their order: each
    /// picture keeps its shape and goes under the shortest column. Only the pictures on the screen are drawn (and
    /// loaded), and near the end the next page is read. A click shows the post in the slideshow.
    pub fn mosaic_page(&mut self, ui: &mut egui::Ui) {
        self.zoom_mosaic(ui);
        let favorites = self.mode == Mode::Favorites;
        let rect = ui.available_rect_before_wrap();
        // Beta (29): the artist page's head goes over its mosaic.
        let head = if self.artist_page().is_some() { ARTIST_HEAD } else { 0.0 };
        let head_at = |top: f32| egui::Rect::from_min_size(egui::pos2(rect.left(), top + TOP_INSET), Vec2::new(rect.width() - theme::S2, head));
        let ratios: Vec<f32> = self.list().iter().map(|x| if x.width > 0 && x.height > 0 { x.height as f32 / x.width as f32 } else { self.ratios.get(&x.preview_file_url).copied().unwrap_or(1.0) }).collect();
        if ratios.is_empty() {
            if let Some((text, site)) = self.artist_head(ui, head_at(rect.top())) {
                self.start_search_on(&text, Some(site));
                return;
            }
            let text = if favorites {
                "No favorites to show."
            } else if self.search.as_ref().is_some_and(|s| s.loading) {
                // The posts are still being read: a mosaic of silhouettes that the pictures will fill.
                const SHAPES: [f32; 8] = [1.4, 0.75, 1.0, 1.25, 0.66, 1.5, 0.9, 1.1];
                let target = self.number("readingThumbWidth") as f32;
                let shapes: Vec<f32> = SHAPES.iter().cycle().take(200).copied().collect();
                let (cells, _, _) = masonry(&shapes, rect.width() - theme::S2, target);
                for cell in cells.iter().map(|c| c.translate(rect.min.to_vec2() + Vec2::new(0.0, head))).filter(|c| c.intersects(rect)) {
                    silhouette(ui, cell, false, 1.0);
                }
                return;
            } else if self.reading_list && super::session::following(&self.store).is_empty() {
                "Nothing followed yet. Search for an artist or tag and press Follow."
            } else {
                "No posts."
            };
            // Posts were found but the filters hid them all: say so under it.
            let why = self.search.as_ref().filter(|_| !favorites).map(|s| super::sites::hidden_reason(s.hidden())).unwrap_or_default();
            let text = if why.is_empty() { text.to_string() } else { format!("{text}\n{}{}", why[..1].to_uppercase(), &why[1..]) };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text,egui::FontId::proportional(16.0), tok(ui.ctx()).text2);
            return;
        }
        let target = self.number("readingThumbWidth") as f32;
        // A list read again starts from the top.
        let generation = if favorites { self.fav_view } else { self.search.as_ref().map_or(0, |s| s.generation) };
        // The days are read again only when the list changes, not on every frame.
        let dates = self.flag("mosaicDates").then(|| {
            let shuffled = self.search.as_ref().filter(|_| !favorites).map_or(0, |s| s.shuffled);
            let key = egui::Id::new(("mosaic days", self.mode as usize, generation, ratios.len(), shuffled));
            ui.ctx().data(|d| d.get_temp::<std::sync::Arc<(Vec<usize>, Vec<Option<chrono::NaiveDate>>)>>(key)).unwrap_or_else(|| {
                let days: Vec<_> = self.list().iter().map(post_day).collect();
                let dates = std::sync::Arc::new((day_starts(&days), days));
                ui.ctx().data_mut(|d| d.insert_temp(key, dates.clone()));
                dates
            })
        });
        // Beta (130): following the slideshow in its own window, in rows, so that it goes on the way text is read.
        let two = self.two_screens();
        let (mut cells, mut headers, mut total, column) = match &dates {
            Some(dates) => rows_in_sections(&ratios, &dates.0, rect.width() - theme::S2, target),
            None if two => rows_in_sections(&ratios, &[], rect.width() - theme::S2, target),
            None => {
                let (cells, total, column) = masonry(&ratios, rect.width() - theme::S2, target);
                (cells, vec![], total, column)
            }
        };
        if head > 0.0 {
            cells.iter_mut().for_each(|c| *c = c.translate(Vec2::new(0.0, head)));
            headers.iter_mut().for_each(|(at, _)| at.y += head);
            total += head;
        }
        // Wide columns get the sites' larger samples, as their thumbnails are about 150 px.
        let big = column * ui.ctx().pixels_per_point() > 200.0;
        let (mut go, mut near_end, mut fave, mut artist_search, mut resort) = (None, false, None, None, None);
        egui::ScrollArea::vertical().id_salt(("mosaic", self.mode as usize, generation)).auto_shrink(false).show_viewport(ui, |ui, viewport| {
            ui.set_height(total);
            near_end = viewport.bottom() + rect.height() >= total;
            let origin = ui.max_rect().min.to_vec2();
            if head > 0.0 && viewport.top() < TOP_INSET + head {
                resort = self.artist_head(ui, head_at(ui.max_rect().top()));
            }
            // The post the slideshow is on, about a third of the way down the window.
            let third = |cell: &egui::Rect| egui::Rect::from_min_size(egui::pos2(cell.left(), cell.center().y - rect.height() / 3.0), Vec2::new(1.0, 1.0)).translate(origin);
            if std::mem::take(&mut self.mosaic_seek) {
                // Back from the slideshow.
                if let Some(cell) = cells.get(self.idx()) {
                    ui.scroll_to_rect_animation(third(cell), Some(egui::Align::Min), egui::style::ScrollAnimation::none());
                    let now = ui.input(|i| i.time);
                    let idx = self.idx();
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("mosaic flash"), (idx, now)));
                }
            }
            // Beta (130): when the slideshow in its own window moves on out of sight, the mosaic goes after it, unless
            // it was scrolled away from the one before.
            if two {
                let here = (self.mode as usize, generation, self.idx());
                let before = self.second.followed.replace(here);
                let looking = before.filter(|b| (b.0, b.1) == (here.0, here.1)).is_none_or(|b| cells.get(b.2).is_some_and(|c| c.intersects(viewport)));
                let sight = viewport.with_min_y(viewport.top() + TOP_INSET);
                if let Some(cell) = cells.get(here.2).filter(|c| before != Some(here) && looking && !sight.contains_rect(**c)) {
                    ui.scroll_to_rect(third(cell), Some(egui::Align::Min));
                }
            }
            // The post the slideshow was on flashes twice, so the eye finds where it was.
            const FLASH: f64 = 1.8;
            let flash = ui.ctx().data(|d| d.get_temp::<(usize, f64)>(egui::Id::new("mosaic flash"))).and_then(|(n, at)| {
                let p = (ui.input(|i| i.time) - at) / FLASH;
                (p < 1.0).then_some((n, p as f32))
            });
            let t = tok(ui.ctx());
            let url_of = |slide: &Slide| {
                let video = slide.media_type == MediaType::Video;
                slide.sample_file_url.clone().filter(|u| big && !video && !u.is_empty()).unwrap_or_else(|| slide.preview_file_url.clone())
            };
            // The first screen comes out at once when all its pictures are here (or after a while, if some are
            // slow): till then they are silhouettes, and those whose picture has come stand out, like a loading
            // bar. Then they come out from the top down.
            let ctx = ui.ctx().clone();
            let now = ctx.input(|i| i.time);
            let key = egui::Id::new(("mosaic reveal", self.mode as usize, generation));
            let (since, mut reveal) = ctx.data(|d| d.get_temp::<(f64, Option<f64>)>(key)).unwrap_or((now, None));
            if reveal.is_none() {
                let visible: Vec<String> = cells.iter().enumerate().filter(|(_, c)| c.intersects(viewport)).map(|(n, _)| super::media::thumb(&super::downloads::display_url(&self.copies, &url_of(&self.list()[n])))).collect();
                let here = visible.iter().filter(|u| matches!(self.media.get(u), Some(State::Ready(_) | State::Failed(_)))).count();
                if here == visible.len() || now - since > 8.0 {
                    reveal = Some(now);
                }
            }
            const WAVE: f64 = 0.35;
            let spread = (theme::fade() as f64 / 0.14 * WAVE).min(1.0);
            let length = spread + theme::fade() as f64;
            let veiling = reveal.is_none_or(|at| now - at < length);
            ctx.data_mut(|d| d.insert_temp(key, (since, reveal)));
            if veiling {
                ctx.request_repaint();
            }
            if let Some(dates) = &dates {
                let today = chrono::Local::now().date_naive();
                for ((at, room), start) in headers.iter().zip(&dates.0) {
                    let header = egui::Rect::from_min_size(*at, Vec2::new(*room, SECTION_HEADER));
                    if header.intersects(viewport) {
                        // The short date where the long one doesn't fit over the day's pictures in this row.
                        let painter = ui.painter().with_clip_rect(header.translate(origin));
                        let layout = |text: String| painter.layout_no_wrap(text, theme::semibold(15.0), t.text);
                        let mut date = layout(day_label(dates.1[*start], today));
                        if date.size().x > *room {
                            date = layout(day_label_short(dates.1[*start], today));
                        }
                        let place = egui::pos2(header.left(), header.center().y - date.size().y / 2.0) + origin;
                        painter.galley(place, date, t.text);
                    }
                }
            }
            let (mut hovered_post, mut hover_motion) = (None, None);
            let blur = self.flag("betaBlurExplicit");
            let show_deleted = self.flag("betaDeleted");
            // Beta (55): looked at already, dimmed (not on the history or the favorites, where all of them are).
            let dim_seen = self.flag("betaSeen") && !favorites && self.search.as_ref().is_none_or(|s| s.text != super::app::HISTORY);
            for (n, cell) in cells.iter().enumerate().filter(|(_, c)| c.intersects(viewport)) {
                let tile = cell.translate(origin);
                // What the tile needs of its post, without a copy of the post on every frame.
                let hovered = ui.rect_contains_pointer(tile);
                let slide = &self.list()[n];
                let (video, url, faved) = (slide.media_type == MediaType::Video, url_of(slide), self.fav.contains(slide));
                let (gif, veiled) = (slide.media_type == MediaType::Gif, blur && slide.explicit);
                let gone = slide.deleted && show_deleted;
                // A gif or video under the pointer moves in its tile (after a moment, so a pass over the mosaic loads nothing).
                let motion = (hovered && (video || gif)).then(|| self.shown_url(slide));
                let artist = if hovered { artist_of(slide).map(|a| (a, slide.site_id.clone())) } else { None };
                if hovered && super::favorites::lacks_tag_groups(slide) {
                    hovered_post = Some(slide.clone());
                }
                let id = ui.id().with(("post", n));
                let veil = veiling.then(|| {
                    let Some(at) = reveal else { return 0.0 };
                    let delay = ((cell.top() - viewport.top()) / viewport.height().max(1.0)).clamp(0.0, 1.0) as f64 * spread;
                    let fade = theme::fade() as f64;
                    if fade == 0.0 { 1.0 } else { ((now - at - delay) / fade).clamp(0.0, 1.0) as f32 }
                });
                let response = self.tile_in(ui, tile, id, &url, veil);
                if let Some(file) = motion {
                    const WAIT: f64 = 0.3;
                    let since = self.hover_motion.as_ref().filter(|(f, _)| *f == file).map_or(now, |(_, at)| *at);
                    if now - since < WAIT {
                        ctx.request_repaint_after(std::time::Duration::from_secs_f64(WAIT - (now - since)));
                    } else if gif {
                        self.media.request(&self.engine, &file);
                        if let Some(State::Ready(p)) = self.media.get(&file) {
                            let elapsed = std::time::Duration::from_secs_f64(now - since - WAIT);
                            super::app::paint_fit(ui, tile, &p.frame_at(elapsed).texture, p.size, 1.0, TILE_RADIUS as f32);
                            if let Some(next) = p.next_frame_in(elapsed) {
                                ctx.request_repaint_after(next);
                            }
                        }
                    } else {
                        self.preview_video = Some(file.clone());
                        if let Some(player) = self.video.as_ref().filter(|p| p.url == format!("{}{file}", super::app::PREVIEW)) {
                            player.paint(ui, tile);
                        }
                    }
                    hover_motion = Some((file, since));
                }
                // Beta (60): an explicit post stays blurred until the pointer is over it.
                if veiled {
                    let k = ctx.animate_bool_with_time(id.with("blur"), !hovered, theme::smooth());
                    if k > 0.0 {
                        let look = super::glass::Look { radius: TILE_RADIUS as f32, tint: egui::Color32::TRANSPARENT, passes: 6 };
                        ui.painter().add(super::glass::frost(&ctx, tile, look, k));
                    }
                }
                // Beta (86): deleted on its site since it was faved.
                if gone {
                    let mark = egui::Rect::from_min_size(egui::pos2(tile.left() + 6.0, tile.top() + 6.0), Vec2::new(58.0, 20.0));
                    theme::badge(ui, mark, "deleted".into(), theme::medium(11.0), egui::Color32::from_rgb(0xff, 0x8a, 0x80));
                }
                if dim_seen && !hovered && self.viewed.has_seen(&super::app::post_key(&self.list()[n])) {
                    ui.painter().rect_filled(tile, TILE_RADIUS, t.base.gamma_multiply(0.55));
                }
                if !favorites && faved {
                    ui.painter().rect_stroke(tile, TILE_RADIUS, egui::Stroke::new(2.0, t.accent), egui::StrokeKind::Inside);
                }
                if let Some((_, p)) = flash.filter(|(f, _)| *f == n) {
                    let pulse = (p * 2.0 * std::f32::consts::TAU).cos() * -0.5 + 0.5;
                    let fade = 1.0 - p;
                    ui.painter().rect_filled(tile, TILE_RADIUS, egui::Color32::WHITE.gamma_multiply(0.35 * pulse * fade));
                    ui.painter().rect_stroke(tile, TILE_RADIUS, egui::Stroke::new(3.0, t.accent.gamma_multiply(fade)), egui::StrokeKind::Inside);
                    ui.ctx().request_repaint();
                }
                if video {
                    theme::badge(ui, egui::Rect::from_min_size(tile.min + Vec2::splat(6.0), Vec2::splat(24.0)), theme::glyph_text(icon::PLAY), theme::icon_font(12.0), egui::Color32::WHITE);
                } else if gif {
                    theme::badge(ui, egui::Rect::from_min_size(tile.min + Vec2::splat(6.0), Vec2::new(34.0, 24.0)), "GIF".into(), theme::semibold(11.0), egui::Color32::WHITE);
                }
                if hovered {
                    let corner = egui::Rect::from_min_size(egui::pos2(tile.right() - 34.0, tile.top() + 6.0), Vec2::splat(28.0));
                    let tip = if faved { "Remove from the favorites" } else { "Add to the favorites" };
                    if theme::overlay_button(ui, corner, id.with("heart"), theme::heart_text(faved), theme::heart_font(faved, 15.0), if faved { t.accent } else { egui::Color32::WHITE }, tip).clicked() {
                        fave = Some(self.list()[n].clone());
                    }
                    if let Some((name, site)) = artist {
                        if theme::overlay_chip(ui, tile, id.with("artist"), &name.replace('_', " ")).clicked() {
                            artist_search = Some((name, site));
                        }
                    }
                }
                if response.clicked() {
                    go = Some(n);
                }
                if response.secondary_clicked() {
                    self.copy_picture(&self.list()[n].clone());
                }
            }
            // Beta (130): the slideshow's picture has a frame, over its neighbours.
            if let Some(cell) = cells.get(self.idx()).filter(|c| two && c.intersects(viewport)) {
                ui.painter().rect_stroke(cell.translate(origin).expand(3.0), TILE_RADIUS + 3, egui::Stroke::new(4.0, t.accent), egui::StrokeKind::Outside);
            }
            self.hovered_post = hovered_post;
            self.hover_motion = hover_motion;
        });
        if near_end && !favorites {
            self.load_more();
        }
        self.size_pill(ui.ctx());
        if let Some(slide) = fave {
            self.toggle_favorite_of(slide);
        }
        if let Some((text, site)) = resort {
            self.start_search_on(&text, Some(site));
        } else if let Some((name, site)) = artist_search {
            match Site::from_id(&site).filter(|_| self.flag("betaArtistPage")) {
                Some(site) => self.open_artist(&name, site),
                None => self.start_search(&name),
            }
        } else if let Some(n) = go {
            // Beta (130): with the slideshow in its own window the picture shows there, and the mosaic stays.
            if !two {
                self.show_mosaic = false;
                self.playing = false;
            }
            self.set_idx(n);
        }
    }

    /// Beta (29): the artist page's head over its mosaic: the name and site, newest or best, Follow (on that site), and
    /// the artist's own pages, one a site (a click opens it in the browser). Returns the search to change to (newest or
    /// best), which the mosaic starts once its tiles are drawn.
    fn artist_head(&mut self, ui: &mut egui::Ui, rect: egui::Rect) -> Option<(String, Site)> {
        let page = self.artist_page().cloned()?;
        let t = tok(ui.ctx());
        let best = self.search.as_ref().is_some_and(|s| s.text != page.name);
        let following = super::session::following(&self.store).iter().any(|(tags, _, _)| *tags == page.name);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        ui.add_space(theme::S2);
        ui.horizontal(|ui| {
            ui.label(RichText::new(page.name.replace('_', " ")).font(theme::semibold(26.0)).color(t.text));
            ui.label(RichText::new(page.site.name()).font(theme::medium(13.0)).color(t.muted));
        });
        ui.add_space(theme::S1);
        let (mut sort, mut follow, mut open) = (None, false, None);
        ui.horizontal(|ui| {
            sort = theme::segmented(ui, &[(icon::HISTORY, "Newest"), (icon::HOT, "Best")], best as usize).filter(|n| (*n == 1) != best);
            let word = if following { "Following" } else { "Follow" };
            let button = theme::button(ui, (theme::glyph(if following { icon::FOLLOWING } else { icon::FOLLOW }, 14.0), word));
            follow = button.on_hover_text(format!("The reading list shows the newest posts of what you follow (on {}).", page.site.name())).clicked();
            let mut hosts: Vec<String> = vec![];
            for url in &page.links {
                let Some(host) = super::net::web_url(url).and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())) else { continue };
                if !hosts.contains(&host) {
                    if theme::chip(ui, &host, false).on_hover_text(url).clicked() {
                        open = Some(url.clone());
                    }
                    hosts.push(host);
                }
            }
        });
        if follow {
            self.toggle_follow(&page.name, Some(page.site));
        }
        if let Some(url) = open {
            let _ = open::that(&url);
        }
        sort.map(|n| (if n == 1 { super::app::best_of(&page.name) } else { page.name.clone() }, page.site))
    }

    /// The picture size and the number of posts, floating at the mosaic's corner.
    fn size_pill(&mut self, ctx: &egui::Context) {
        let (count, loading) = (self.list().len(), self.search.as_ref().is_some_and(|s| s.loading));
        egui::Area::new(egui::Id::new("size pill")).order(egui::Order::Middle).anchor(egui::Align2::RIGHT_BOTTOM, [-theme::S3, -theme::S3]).show(ctx, |ui| {
            super::glass::card(ui, super::glass::bar(ctx), egui::Margin::symmetric(12, 6), |ui| {
                ui.horizontal(|ui| {
                    if self.mode == Mode::Slideshow {
                        ui.label(RichText::new(if loading { "Loading…".to_string() } else { format!("{count} posts") }).small().weak());
                    }
                    ui.spacing_mut().slider_width = 100.0;
                    let mut size = self.number("readingThumbWidth");
                    if ui.add(egui::Slider::new(&mut size, 100.0..=600.0).show_value(false)).on_hover_text("Picture size").changed() {
                        self.set("readingThumbWidth", json!(size));
                    }
                });
            });
        });
    }
}

/// Where pictures go in columns that fill `width`, each column about `target` wide: every picture under the shortest
/// column, starting below the toolbar. Very tall or wide ones are kept within 1:4 and 3:1 (letterboxed).
/// Returns the places, the height of them all and the width of a column.
pub fn masonry(ratios: &[f32], width: f32, target: f32) -> (Vec<egui::Rect>, f32, f32) {
    let columns = ((width + THUMB_GAP) / (target + THUMB_GAP)).floor().max(1.0) as usize;
    let column = (width - THUMB_GAP * (columns - 1) as f32) / columns as f32;
    let mut heights = vec![TOP_INSET; columns];
    let cells = ratios
        .iter()
        .map(|ratio| {
            let c = (0..columns).min_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap_or(0);
            let cell = egui::Rect::from_min_size(egui::pos2(c as f32 * (column + THUMB_GAP), heights[c]), Vec2::new(column, column * ratio.clamp(0.25, 3.0)));
            heights[c] = cell.bottom() + THUMB_GAP;
            cell
        })
        .collect();
    (cells, heights.iter().copied().fold(0.0, f32::max) + theme::S3, column)
}

/// The height of a date over a row of the mosaic split by day.
const SECTION_HEADER: f32 = 40.0;
/// The space between two days in one row.
const DAY_GAP: f32 = theme::S4;

/// The mosaic split by day (`mosaicDates`): rows that fill the width, as many days to a row as fit, each day's date
/// over its first picture, so a day of two pictures doesn't take a row of its own. A row takes the pictures that bring
/// its height nearest to 0.8 × `target`; the last row isn't stretched. `starts` (ascending) are the days' first
/// pictures. Returns the places, each date's place and the room it has in its row, the height of them all and the
/// row height asked for.
pub fn rows_in_sections(ratios: &[f32], starts: &[usize], width: f32, target: f32) -> (Vec<egui::Rect>, Vec<(egui::Pos2, f32)>, f32, f32) {
    let height = target * 0.8;
    let widths: Vec<f32> = ratios.iter().map(|r| height / r.clamp(0.25, 3.0)).collect();
    let starts_day = |n: usize| starts.binary_search(&n).is_ok();
    let gap = |n: usize, first: usize| if n == first { 0.0 } else if starts_day(n) { DAY_GAP } else { THUMB_GAP };
    let (mut cells, mut headers) = (vec![egui::Rect::NOTHING; widths.len()], Vec::with_capacity(starts.len()));
    let (mut top, mut first) = (TOP_INSET, 0);
    while first < widths.len() {
        let (mut end, mut sum, mut gaps, mut full) = (first, 0.0, 0.0, false);
        while end < widths.len() {
            let (s, g) = (sum + widths[end], gaps + gap(end, first));
            if end > first && s + g > width {
                // With this picture the row shrinks, without it it grows: whichever is nearer.
                if (s / (width - g)) < (width - gaps) / sum {
                    (sum, gaps, end) = (s, g, end + 1);
                }
                full = true;
                break;
            }
            (sum, gaps, end) = (s, g, end + 1);
        }
        let scale = if full || sum + gaps > width { (width - gaps) / sum } else { 1.0 };
        let dated = (first..end).any(starts_day);
        let y = top + if dated { SECTION_HEADER } else { 0.0 };
        let mut x = 0.0;
        for n in first..end {
            x += gap(n, first);
            cells[n] = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::new(widths[n] * scale, height * scale));
            x = cells[n].right();
        }
        for n in (first..end).filter(|n| starts_day(*n)) {
            let last = (n + 1..end).find(|k| starts_day(*k)).unwrap_or(end) - 1;
            headers.push((egui::pos2(cells[n].left(), top), cells[last].right() - cells[n].left()));
        }
        top = y + height * scale + if end < widths.len() && starts_day(end) { theme::S3 } else { THUMB_GAP };
        first = end;
    }
    (cells, headers, top + theme::S3, height)
}

/// Where a mosaic gets a new date: wherever a post is from another day (local time) than the one before it.
fn day_starts(days: &[Option<chrono::NaiveDate>]) -> Vec<usize> {
    (0..days.len()).filter(|&n| n == 0 || days[n] != days[n - 1]).collect()
}

/// "Today", "Yesterday", "Monday 9 November", with the year when it isn't this one.
fn day_label(day: Option<chrono::NaiveDate>, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    match day {
        None => "Date unknown".into(),
        Some(d) if d == today => "Today".into(),
        Some(d) if Some(d) == today.pred_opt() => "Yesterday".into(),
        Some(d) if d.year() == today.year() => d.format("%A %-d %B").to_string(),
        Some(d) => d.format("%A %-d %B %Y").to_string(),
    }
}

/// "Today", "Yesterday", "25 Nov", with the year when it isn't this one: for a day with little room in its row.
fn day_label_short(day: Option<chrono::NaiveDate>, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    match day {
        Some(d) if d != today && Some(d) != today.pred_opt() => d.format(if d.year() == today.year() { "%-d %b" } else { "%-d %b %Y" }).to_string(),
        other => day_label(other, today),
    }
}

/// The local day of a post, if the site said when it was posted.
fn post_day(slide: &Slide) -> Option<chrono::NaiveDate> {
    let ts = slide.timestamp();
    (ts > 0).then(|| chrono::DateTime::from_timestamp(ts, 0)).flatten().map(|d| d.with_timezone(&chrono::Local).date_naive())
}

/// A picture's place before it shows: a light passing over it while it is on its way, a coral-tinged surface once
/// it is here. `strength` fades the silhouette as the picture comes out over it.
fn silhouette(ui: &egui::Ui, rect: egui::Rect, here: bool, strength: f32) {
    if strength <= 0.0 {
        return;
    }
    let t = tok(ui.ctx());
    let color = if here {
        t.surface.lerp_to_gamma(t.accent, 0.22)
    } else {
        // The light moves down and to the right across the whole mosaic.
        let time = ui.input(|i| i.time) as f32;
        let wave = 0.5 + 0.5 * (time * 2.4 - (rect.center().x + rect.center().y) * 0.004).sin();
        t.surface.lerp_to_gamma(t.hover, wave * 0.6)
    };
    ui.painter().rect_filled(rect, TILE_RADIUS, color.gamma_multiply(strength));
    ui.ctx().request_repaint();
}

/// The post's artist, where the site says who that is.
pub fn artist_of(slide: &Slide) -> Option<String> {
    let artists = slide.tag_groups.as_ref()?.get("artist")?.as_array()?;
    artists.iter().filter_map(Value::as_str).find(|a| super::favorites::is_artist(a)).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masonry_fills_the_shortest_column_and_keeps_within_the_width() {
        let (cells, total, column) = masonry(&[1.0, 2.0, 1.0, 1.0], 206.0, 100.0);
        assert_eq!(column, 100.0);
        assert_eq!(cells[0].left(), 0.0);
        assert_eq!(cells[1].left(), 106.0);
        // The first column is the shorter one by then.
        assert_eq!((cells[2].left(), cells[2].top()), (0.0, TOP_INSET + 106.0));
        assert!(cells.iter().all(|c| c.right() <= 206.0 && c.bottom() < total));
    }

    #[test]
    fn days_share_rows_that_fill_the_width() {
        let d = |n| chrono::NaiveDate::from_ymd_opt(2026, 11, n);
        let starts = day_starts(&[d(12), d(12), d(11), None]);
        assert_eq!(starts, [0, 2, 3]);
        // Three days of square pictures (80 high and wide at the target 100) fit in one row of 400, each date over its
        // first picture, as wide as its pictures; the last row isn't stretched.
        let (cells, headers, _, height) = rows_in_sections(&[1.0; 4], &starts, 400.0, 100.0);
        assert_eq!(height, 80.0);
        assert!(cells.iter().all(|c| c.top() == TOP_INSET + SECTION_HEADER && c.height() == 80.0));
        assert_eq!(headers.len(), 3);
        assert_eq!(headers[1], (egui::pos2(cells[2].left(), TOP_INSET), 80.0));
        assert_eq!(cells[2].left(), cells[1].right() + DAY_GAP);
        // In 300 a full row takes the fourth picture too (shrinking a little is nearer than growing) and fills the width.
        let (cells, _, _, _) = rows_in_sections(&[1.0; 6], &[0], 300.0, 100.0);
        assert!((cells[3].right() - 300.0).abs() < 0.01 && cells[4].top() > cells[3].bottom());
        let today = d(12).unwrap();
        assert_eq!(day_label(d(12), today), "Today");
        assert_eq!(day_label(d(11), today), "Yesterday");
        assert_eq!(day_label(d(9), today), "Monday 9 November");
        assert_eq!(day_label(chrono::NaiveDate::from_ymd_opt(2025, 1, 2), today), "Thursday 2 January 2025");
        assert_eq!(day_label_short(d(9), today), "9 Nov");
    }
}
