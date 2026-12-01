// Beta (113): an Xbox-style controller through Windows' own XInput (xinput1_4.dll, loaded while the switch is on).
// A thread reads the controllers and leaves the buttons pressed as MSG's actions, which the window takes (`take`).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Pad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Default)]
struct State {
    packet: u32,
    pad: Pad,
}

type GetState = unsafe extern "system" fn(u32, *mut State) -> u32;

/// The buttons and their actions (XINPUT_GAMEPAD_*).
const BUTTONS: [(u16, &str); 13] = [
    (0x0004, "previous"),  // ◀
    (0x0008, "next"),      // ▶
    (0x0100, "previous"),  // LB
    (0x0200, "next"),      // RB
    (0x0001, "back10"),    // ▲
    (0x0002, "forward10"), // ▼
    (0x1000, "playPause"), // A
    (0x2000, "back"),      // B
    (0x4000, "favorite"),  // X
    (0x8000, "toggleTags"), // Y
    (0x0010, "fullscreen"), // Start (Menu)
    (0x0020, "home"),       // Back (View)
    (0x0040, "mute"),       // the left stick pressed
];

/// How far the left stick goes to the side for the next or previous picture (of 32 767).
const FLICK: i16 = 20_000;

/// The thread reads while this is on.
static ON: AtomicBool = AtomicBool::new(false);
static PRESSED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// The actions of the buttons that went down between two readings, and of the left stick flicked to a side.
fn pressed(was: &Pad, now: &Pad) -> Vec<&'static str> {
    let mut actions: Vec<&'static str> = BUTTONS.iter().filter(|(bit, _)| now.buttons & bit != 0 && was.buttons & bit == 0).map(|(_, a)| *a).collect();
    let side = |x: i16| if x > FLICK { 1 } else if x < -FLICK { -1 } else { 0 };
    if side(now.thumb_lx) != side(was.thumb_lx) {
        match side(now.thumb_lx) {
            1 => actions.push("next"),
            -1 => actions.push("previous"),
            _ => {}
        }
    }
    actions
}

/// Starts reading the controllers (once). A controller not there is looked for again every 2 seconds, as asking
/// XInput for a missing one is slow.
pub fn start(wake: Arc<dyn Fn() + Send + Sync>) {
    if ON.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("gamepad".into()).spawn(move || {
        // Safety: Windows' own XInput, and the function as it declares it.
        let lib = ["xinput1_4.dll", "xinput9_1_0.dll"].into_iter().find_map(|name| unsafe { libloading::Library::new(name) }.ok());
        let get = lib.as_ref().and_then(|lib| unsafe { lib.get::<GetState>(b"XInputGetState\0") }.ok());
        let Some(get) = get else {
            ON.store(false, Ordering::SeqCst);
            return;
        };
        let (mut pads, mut look_at) = ([None::<Pad>; 4], [Instant::now(); 4]);
        while ON.load(Ordering::SeqCst) {
            for (n, was) in pads.iter_mut().enumerate() {
                if was.is_none() && Instant::now() < look_at[n] {
                    continue;
                }
                let mut state = State::default();
                if unsafe { get(n as u32, &mut state) } != 0 {
                    (*was, look_at[n]) = (None, Instant::now() + Duration::from_secs(2));
                    continue;
                }
                // A controller just found presses nothing.
                let actions = pressed(&was.unwrap_or(state.pad), &state.pad);
                *was = Some(state.pad);
                if !actions.is_empty() {
                    PRESSED.lock().unwrap_or_else(|e| e.into_inner()).extend(actions);
                    wake();
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
}

pub fn stop() {
    ON.store(false, Ordering::SeqCst);
}

/// The actions pressed since the last time.
pub fn take() -> Vec<&'static str> {
    std::mem::take(&mut *PRESSED.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_the_stick_as_actions() {
        let pad = |buttons: u16, thumb_lx: i16| Pad { buttons, thumb_lx, ..Default::default() };
        // A held from before doesn't count again; X and ▶ just went down.
        assert_eq!(pressed(&pad(0x1000, 0), &pad(0x1000 | 0x4000 | 0x0008, 0)), ["next", "favorite"]);
        assert!(pressed(&pad(0x4000, 0), &pad(0, 0)).is_empty());
        // The stick: once over to a side, not again while it stays there.
        assert_eq!(pressed(&pad(0, 0), &pad(0, -30_000)), ["previous"]);
        assert!(pressed(&pad(0, -30_000), &pad(0, -31_000)).is_empty() && pressed(&pad(0, 0), &pad(0, 15_000)).is_empty());
        assert_eq!(pressed(&pad(0, 5_000), &pad(0, 25_000)), ["next"]);
    }

    /// Asks XInput for the controllers: whatever is plugged in, the call must work (1167 = not connected).
    #[test]
    fn xinput_answers() {
        let lib = unsafe { libloading::Library::new("xinput1_4.dll") }.expect("Windows' XInput");
        let get = unsafe { lib.get::<GetState>(b"XInputGetState\0") }.expect("XInputGetState");
        let mut state = State::default();
        let answer = unsafe { get(0, &mut state) };
        assert!(answer == 0 || answer == 1167, "XInputGetState gave {answer}");
    }
}
