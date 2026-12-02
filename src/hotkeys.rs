// Hotkeys are saved as in the web version (settings.json → appHotkeys): action id → JS key codes, with
// 256 added for Ctrl, 512 for Shift and 1024 for Alt. (In the web version's own header 256 is Ctrl.)
use crate::store::Store;
use eframe::egui::{Event, Key, Modifiers, PointerButton};
use serde_json::Value;
use std::collections::HashMap;

pub const CTRL: u32 = 256;
pub const SHIFT: u32 = 512;
pub const ALT: u32 = 1024;

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub defaults: &'static [u32],
}

pub const ACTIONS: [Action; 35] = [
    Action { id: "previous", label: "Previous", defaults: &[37, 65] },
    Action { id: "next", label: "Next", defaults: &[39, 68] },
    Action { id: "back10", label: "Back 10", defaults: &[87] },
    Action { id: "forward10", label: "Forward 10", defaults: &[83] },
    Action { id: "playPause", label: "Play / pause", defaults: &[32] },
    Action { id: "autoFit", label: "Toggle auto-fit", defaults: &[70] },
    Action { id: "openSource", label: "Open post in browser", defaults: &[69] },
    Action { id: "download", label: "Download the image", defaults: &[76] },
    Action { id: "favorite", label: "Fave / unfave", defaults: &[71] },
    Action { id: "toggleTags", label: "Show / hide tags", defaults: &[82] },
    Action { id: "openFavorites", label: "Favorites", defaults: &[CTRL + 70] },
    Action { id: "openSettings", label: "Open / close settings", defaults: &[CTRL + 83] },
    Action { id: "showInterface", label: "Show / hide the controls", defaults: &[85] },
    Action { id: "home", label: "Front page", defaults: &[36] },
    Action { id: "openPools", label: "Saved pools", defaults: &[80] },
    Action { id: "openReadingList", label: "Reading list", defaults: &[78] },
    Action { id: "mute", label: "Sound off / on", defaults: &[77] },
    Action { id: "fullscreen", label: "Fullscreen", defaults: &[122] },
    Action { id: "panic", label: "Panic: hide the window and turn the sound off", defaults: &[123] },
    // Beta (see beta_of).
    Action { id: "shuffle", label: "Shuffle the list", defaults: &[88] },
    Action { id: "slower", label: "More seconds a slide", defaults: &[187] },
    Action { id: "faster", label: "Fewer seconds a slide", defaults: &[189] },
    Action { id: "copyLink", label: "Copy the post's link", defaults: &[67] },
    Action { id: "showInFolder", label: "Show the file in its folder", defaults: &[79] },
    Action { id: "unfave", label: "Remove the favorite at once (going through favorites)", defaults: &[46] },
    Action { id: "undoUnfave", label: "Put the removed favorite back", defaults: &[CTRL + 90] },
    Action { id: "present", label: "Present: only safe posts, nothing over them, the other keys locked", defaults: &[116] },
    Action { id: "palette", label: "Command palette: actions, pages and saved searches by name", defaults: &[CTRL + 75] },
    Action { id: "wallpaper", label: "The picture as the desktop's wallpaper", defaults: &[66] },
    Action { id: "voteUp", label: "Vote up on e621", defaults: &[] },
    Action { id: "voteDown", label: "Vote down on e621", defaults: &[] },
    Action { id: "seekBack", label: "The video 5 s back", defaults: &[SHIFT + 37] },
    Action { id: "seekForward", label: "The video 5 s forward", defaults: &[SHIFT + 39] },
    Action { id: "videoSlower", label: "Videos slower", defaults: &[219] },
    Action { id: "videoFaster", label: "Videos faster", defaults: &[221] },
];

/// Beta (112): a key with several actions does the picture's own first and moves to another picture last, so a key
/// for "fave" and "next" faves the one on the screen.
pub fn moving_last(actions: &mut [&'static str]) {
    actions.sort_by_key(|a| matches!(*a, "previous" | "next" | "back10" | "forward10"));
}

/// The Settings › Beta switch an action belongs to: without it the action isn't listed and its key does nothing.
pub fn beta_of(id: &str) -> Option<&'static str> {
    match id {
        "shuffle" => Some("betaShuffle"),
        "slower" | "faster" => Some("betaTempoKeys"),
        "copyLink" | "showInFolder" => Some("betaFileActions"),
        "unfave" | "undoUnfave" => Some("betaCleanup"),
        "present" => Some("betaPresent"),
        "palette" => Some("betaPalette"),
        "wallpaper" => Some("betaWallpaper"),
        "voteUp" | "voteDown" => Some("betaE621Votes"),
        "seekBack" | "seekForward" | "videoSlower" | "videoFaster" => Some("betaVideoKeys"),
        _ => None,
    }
}

const KEYS: [(Key, u32); 67] = [
    (Key::A, 65), (Key::B, 66), (Key::C, 67), (Key::D, 68), (Key::E, 69), (Key::F, 70), (Key::G, 71), (Key::H, 72),
    (Key::I, 73), (Key::J, 74), (Key::K, 75), (Key::L, 76), (Key::M, 77), (Key::N, 78), (Key::O, 79), (Key::P, 80),
    (Key::Q, 81), (Key::R, 82), (Key::S, 83), (Key::T, 84), (Key::U, 85), (Key::V, 86), (Key::W, 87), (Key::X, 88),
    (Key::Y, 89), (Key::Z, 90),
    (Key::Num0, 48), (Key::Num1, 49), (Key::Num2, 50), (Key::Num3, 51), (Key::Num4, 52),
    (Key::Num5, 53), (Key::Num6, 54), (Key::Num7, 55), (Key::Num8, 56), (Key::Num9, 57),
    (Key::ArrowLeft, 37), (Key::ArrowUp, 38), (Key::ArrowRight, 39), (Key::ArrowDown, 40),
    (Key::Space, 32), (Key::Enter, 13), (Key::Tab, 9), (Key::Escape, 27),
    (Key::PageUp, 33), (Key::PageDown, 34), (Key::End, 35), (Key::Home, 36),
    (Key::F1, 112), (Key::F2, 113), (Key::F3, 114), (Key::F4, 115), (Key::F5, 116), (Key::F6, 117),
    (Key::F7, 118), (Key::F8, 119), (Key::F9, 120), (Key::F10, 121), (Key::F11, 122), (Key::F12, 123),
    (Key::Delete, 46), (Key::Insert, 45),
    // + on its own key or the number pad, and = (+ with Shift on some keyboards), as in the web version.
    (Key::Plus, 187), (Key::Equals, 187), (Key::Minus, 189),
    (Key::OpenBracket, 219), (Key::CloseBracket, 221),
];

pub fn code_of(key: Key, m: Modifiers) -> Option<u32> {
    let base = KEYS.iter().find(|(k, _)| *k == key)?.1;
    Some(base + if m.ctrl || m.command { CTRL } else { 0 } + if m.shift { SHIFT } else { 0 } + if m.alt { ALT } else { 0 })
}

// Mouse bindings use base codes of their own (below 256, clear of the key codes and the modifier bits).
// The primary button is left out: it is the UI's own click.
const MOUSE: [(u32, &str); 6] = [
    (201, "Right click"), (202, "Middle click"), (203, "Mouse back"), (204, "Mouse forward"),
    (205, "Wheel up"), (206, "Wheel down"),
];

/// The code of a mouse event (a button going down, or a wheel step), if it can be bound.
pub fn mouse_code_of(event: &Event) -> Option<u32> {
    let (base, m) = match event {
        Event::PointerButton { button, pressed: true, modifiers, .. } => (
            match button {
                PointerButton::Secondary => 201,
                PointerButton::Middle => 202,
                PointerButton::Extra1 => 203,
                PointerButton::Extra2 => 204,
                PointerButton::Primary => return None,
            },
            *modifiers,
        ),
        Event::MouseWheel { delta, modifiers, .. } if delta.y != 0.0 => (if delta.y > 0.0 { 205 } else { 206 }, *modifiers),
        _ => return None,
    };
    Some(base + if m.ctrl || m.command { CTRL } else { 0 } + if m.shift { SHIFT } else { 0 } + if m.alt { ALT } else { 0 })
}

/// The wheel, without modifiers.
pub fn is_wheel(code: u32) -> bool {
    code == 205 || code == 206
}

/// "Ctrl+F", "Left" ...
pub fn label(code: u32) -> String {
    let base = code & !(CTRL | SHIFT | ALT);
    let name = KEYS.iter().find(|(_, c)| *c == base).map(|(k, _)| k.name().to_string())
        .or_else(|| MOUSE.iter().find(|(c, _)| *c == base).map(|(_, n)| n.to_string()))
        .unwrap_or_else(|| format!("#{base}"));
    let mut text = String::new();
    for (bit, prefix) in [(CTRL, "Ctrl+"), (SHIFT, "Shift+"), (ALT, "Alt+")] {
        if code & bit != 0 {
            text += prefix;
        }
    }
    text + &name
}

pub struct Hotkeys {
    pub map: HashMap<String, Vec<u32>>,
}

impl Hotkeys {
    pub fn load(store: &Store) -> Hotkeys {
        let mut map: HashMap<String, Vec<u32>> = ACTIONS.iter().map(|a| (a.id.to_string(), a.defaults.to_vec())).collect();
        if let Some(Value::Object(saved)) = store.get("appHotkeys") {
            for (id, codes) in saved {
                if let (Some(slot), Value::Array(codes)) = (map.get_mut(&id), codes) {
                    *slot = codes.iter().filter_map(Value::as_u64).map(|c| c as u32).collect();
                }
            }
        }
        Hotkeys { map }
    }

    pub fn to_value(&self) -> Value {
        Value::Object(ACTIONS.iter().map(|a| (a.id.to_string(), Value::from(self.map[a.id].clone()))).collect())
    }

    /// The actions whose key went down in this frame's events.
    /// `mouse` tells whether mouse bindings count now (not over the settings or pools page).
    pub fn pressed(&self, events: &[Event], text_focus: bool, mouse: bool) -> Vec<&'static str> {
        let mut out = vec![];
        for event in events {
            let code = match event {
                Event::Key { key, pressed: true, repeat: false, modifiers, .. } => code_of(*key, *modifiers),
                _ if mouse => mouse_code_of(event),
                _ => None,
            };
            let Some(code) = code else { continue };
            // Typing in a box: only keys with Ctrl/Alt count, and F1–F12, which type nothing (the panic key works there too).
            if text_focus && code & (CTRL | ALT) == 0 && !(112..=123).contains(&code) {
                continue;
            }
            for action in &ACTIONS {
                if self.map[action.id].contains(&code) {
                    out.push(action.id);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_labels() {
        assert_eq!(code_of(Key::F, Modifiers::CTRL), Some(CTRL + 70));
        assert_eq!(code_of(Key::ArrowLeft, Modifiers::NONE), Some(37));
        assert_eq!(label(CTRL + 70), "Ctrl+F");
        assert_eq!(label(37), Key::ArrowLeft.name());
        assert_eq!(label(SHIFT + 202), "Shift+Middle click");
        assert_eq!(code_of(Key::CloseBracket, Modifiers::NONE), Some(221));
        assert_eq!(code_of(Key::ArrowRight, Modifiers::SHIFT), Some(SHIFT + 39));
        assert_eq!(beta_of("videoFaster"), Some("betaVideoKeys"));
        let wheel = Event::MouseWheel { unit: eframe::egui::MouseWheelUnit::Line, phase: eframe::egui::TouchPhase::Move, delta: eframe::egui::vec2(0.0, -1.0), modifiers: Modifiers::CTRL };
        assert_eq!(mouse_code_of(&wheel), Some(CTRL + 206));
    }

    #[test]
    fn a_key_with_several_actions_moves_last() {
        let mut actions = ["next", "favorite", "download"];
        moving_last(&mut actions);
        assert_eq!(actions, ["favorite", "download", "next"]);
    }

    #[test]
    fn typing_in_a_box_leaves_the_function_keys() {
        let map = ACTIONS.iter().map(|a| (a.id.to_string(), a.defaults.to_vec())).collect();
        let press = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert_eq!(Hotkeys { map }.pressed(&[press(Key::M), press(Key::F12)], true, true), ["panic"]);
    }
}
