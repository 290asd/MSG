// Beta (23): MSG's icon in the notification area, a minimized MSG kept there instead of the taskbar, and Windows
// notifications of new posts in the reading list, read in the background while MSG isn't in front.
// The icon has a thread and a hidden window of its own for Windows' messages, as winit's window can't take them.
use super::session::Engine;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[repr(C)]
struct WindowClass {
    size: u32,
    style: u32,
    procedure: extern "system" fn(isize, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu: *const u16,
    name: *const u16,
    small_icon: isize,
}

#[repr(C)]
struct Message {
    window: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: [i32; 2],
    private: u32,
}

/// NOTIFYICONDATAW.
#[repr(C)]
struct IconData {
    size: u32,
    window: isize,
    id: u32,
    flags: u32,
    callback: u32,
    icon: isize,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    balloon_icon: isize,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(class: *const WindowClass) -> u16;
    fn CreateWindowExW(ex_style: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, instance: isize, param: *const c_void) -> isize;
    fn DefWindowProcW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(message: *mut Message, window: isize, first: u32, last: u32) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
    fn DestroyWindow(window: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn LoadImageW(instance: isize, name: *const u16, kind: u32, cx: i32, cy: i32, load: u32) -> isize;
    fn GetSystemMetrics(index: i32) -> i32;
    fn ShowWindow(window: isize, command: i32) -> i32;
    fn SetForegroundWindow(window: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *mut IconData) -> i32;
}

type Subclass = extern "system" fn(isize, u32, usize, isize, usize, usize) -> isize;

#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(window: isize, procedure: Subclass, id: usize, data: usize) -> i32;
    fn DefSubclassProc(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
}

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;
const NIF_INFO: u32 = 0x10;
const NIF_SHOWTIP: u32 = 0x80;
/// The balloon with the app's own icon, large.
const NIIF_USER: u32 = 0x4;
const NIIF_LARGE_ICON: u32 = 0x20;
const WM_CLOSE: u32 = 0x10;
const WM_DESTROY: u32 = 0x2;
const WM_SIZE: u32 = 0x5;
const SIZE_MINIMIZED: usize = 1;
const WM_LBUTTONUP: u32 = 0x202;
const NIN_SELECT: u32 = 0x400;
const NIN_BALLOONUSERCLICK: u32 = 0x405;
/// What the icon sends its window.
const CALLBACK: u32 = 0x8001;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;

/// The icon's hidden window (0: no icon), MSG's own window, and whether MSG has the focus.
static TRAY: AtomicIsize = AtomicIsize::new(0);
static MAIN: AtomicIsize = AtomicIsize::new(0);
static FOCUSED: AtomicBool = AtomicBool::new(true);
/// A click on a notification: the window shows the reading list.
static OPEN_HOME: AtomicBool = AtomicBool::new(false);
/// The background reading's round: a stop or a new start ends the one before.
static ROUND: AtomicU32 = AtomicU32::new(0);
static WAKE: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_into(target: &mut [u16], text: &str) {
    let room = target.len() - 1;
    for (slot, unit) in target.iter_mut().zip(text.encode_utf16().take(room).chain(std::iter::once(0))) {
        *slot = unit;
    }
}

fn icon_data(window: isize) -> IconData {
    // Safety: a plain C struct of numbers and arrays, all zero to start with.
    let mut data: IconData = unsafe { std::mem::zeroed() };
    data.size = std::mem::size_of::<IconData>() as u32;
    data.window = window;
    data.id = 1;
    data
}

/// MSG back in front from the icon: shown, restored and given the focus.
fn show_main() {
    let main = MAIN.load(Ordering::SeqCst);
    if main != 0 {
        unsafe {
            ShowWindow(main, SW_SHOW);
            ShowWindow(main, SW_RESTORE);
            SetForegroundWindow(main);
        }
    }
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

extern "system" fn procedure(window: isize, message: u32, wparam: usize, lparam: isize) -> isize {
    match message {
        CALLBACK => match (lparam & 0xffff) as u32 {
            WM_LBUTTONUP | NIN_SELECT => show_main(),
            NIN_BALLOONUSERCLICK => {
                OPEN_HOME.store(true, Ordering::SeqCst);
                show_main();
            }
            _ => {}
        },
        WM_CLOSE => {
            let mut data = icon_data(window);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &mut data);
                DestroyWindow(window);
            }
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

/// MSG's window minimized leaves the taskbar while the icon is there (eframe draws nothing while it is minimized,
/// so this is told by Windows' own message, ahead of winit).
extern "system" fn main_window(window: isize, message: u32, wparam: usize, lparam: isize, _id: usize, _data: usize) -> isize {
    let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
    if message == WM_SIZE && wparam == SIZE_MINIMIZED && TRAY.load(Ordering::SeqCst) != 0 {
        unsafe { ShowWindow(window, SW_HIDE) };
    }
    result
}

/// Puts MSG's icon in the notification area (once); `main` is MSG's window. Called on the window's own thread.
pub fn start(main: isize, wake: Arc<dyn Fn() + Send + Sync>) {
    if MAIN.swap(main, Ordering::SeqCst) != main {
        unsafe { SetWindowSubclass(main, main_window, 1, 0) };
    }
    let _ = WAKE.set(wake);
    if TRAY.load(Ordering::SeqCst) != 0 {
        return;
    }
    let _ = std::thread::Builder::new().name("tray".into()).spawn(|| unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let name = wide("MSG tray");
        // build.rs puts the icon in the exe as resource 1 (MAKEINTRESOURCE: the number in place of a name).
        let icon = LoadImageW(instance, std::ptr::without_provenance(1), 1, GetSystemMetrics(49), GetSystemMetrics(50), 0);
        let class = WindowClass { size: std::mem::size_of::<WindowClass>() as u32, style: 0, procedure, class_extra: 0, window_extra: 0, instance, icon, cursor: 0, background: 0, menu: std::ptr::null(), name: name.as_ptr(), small_icon: icon };
        RegisterClassExW(&class);
        // A message-only window (its parent HWND_MESSAGE): never shown.
        let window = CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0, 0, 0, 0, 0, -3, 0, instance, std::ptr::null());
        if window == 0 {
            return;
        }
        let mut data = icon_data(window);
        data.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.callback = CALLBACK;
        data.icon = icon;
        copy_into(&mut data.tip, "MSG");
        if Shell_NotifyIconW(NIM_ADD, &mut data) == 0 {
            DestroyWindow(window);
            return;
        }
        data.version = 4;
        Shell_NotifyIconW(NIM_SETVERSION, &mut data);
        TRAY.store(window, Ordering::SeqCst);
        let mut message: Message = std::mem::zeroed();
        while GetMessageW(&mut message, 0, 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        TRAY.store(0, Ordering::SeqCst);
    });
}

/// Takes the icon away, and ends the background reading.
pub fn stop() {
    ROUND.fetch_add(1, Ordering::SeqCst);
    let tray = TRAY.load(Ordering::SeqCst);
    if tray != 0 {
        unsafe { PostMessageW(tray, WM_CLOSE, 0, 0) };
    }
}

pub fn set_focused(focused: bool) {
    FOCUSED.store(focused, Ordering::SeqCst);
}

/// Whether a notification was clicked since the last time.
pub fn take_open_home() -> bool {
    OPEN_HOME.swap(false, Ordering::SeqCst)
}

/// A Windows notification from MSG's icon. False when there is no icon.
pub fn notify(title: &str, text: &str) -> bool {
    let tray = TRAY.load(Ordering::SeqCst);
    if tray == 0 {
        return false;
    }
    let mut data = icon_data(tray);
    data.flags = NIF_INFO;
    data.info_flags = NIIF_USER | NIIF_LARGE_ICON;
    copy_into(&mut data.info_title, title);
    copy_into(&mut data.info, text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut data) != 0 }
}

/// Reads the reading list now and tells of the posts newer than the newest one seen before (`notifySeen`), unless
/// MSG is in front (or `always`). The first reading only notes where things are. Returns the notification's words.
pub fn check(engine: &Engine, always: bool) -> Option<(String, String)> {
    let found = super::session::reading_list_now(engine);
    let seen = engine.store.number("notifySeen") as i64;
    let newest = found.iter().map(|(time, _)| *time).max()?;
    let words = super::session::new_posts_text(&found, seen).filter(|_| seen > 0);
    if let Some((title, text)) = words.as_ref().filter(|_| always || !FOCUSED.load(Ordering::SeqCst)) {
        notify(&format!("MSG: {title}"), &format!("From {text}. Click to see them."));
    }
    if newest > seen {
        engine.store.data.lock().unwrap_or_else(|e| e.into_inner()).insert("notifySeen".into(), serde_json::json!(newest));
        engine.store.save();
    }
    words
}

/// Reads the reading list in the background every `notifyMinutes`, the first time a minute after the start.
pub fn watch(engine: Engine) {
    let round = ROUND.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = std::thread::Builder::new().name("new posts".into()).spawn(move || {
        let mut wait = Duration::from_secs(60);
        loop {
            // Slept a second at a time, so a stop ends it soon.
            let mut slept = Duration::ZERO;
            while slept < wait {
                if ROUND.load(Ordering::SeqCst) != round {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
                slept += Duration::from_secs(1);
            }
            if !engine.store.flag("offlineMode") {
                check(&engine, false);
            }
            wait = Duration::from_secs((engine.store.number("notifyMinutes").max(5.0) * 60.0) as u64);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Puts the icon up for a moment and takes it away, telling each step (run by hand: it touches the taskbar).
    #[test]
    #[ignore]
    fn the_icon_goes_up_and_away() {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let name = wide("MSG tray test");
            let icon = LoadImageW(instance, std::ptr::without_provenance(1), 1, GetSystemMetrics(49), GetSystemMetrics(50), 0);
            let class = WindowClass { size: std::mem::size_of::<WindowClass>() as u32, style: 0, procedure, class_extra: 0, window_extra: 0, instance, icon, cursor: 0, background: 0, menu: std::ptr::null(), name: name.as_ptr(), small_icon: icon };
            let atom = RegisterClassExW(&class);
            let window = CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0, 0, 0, 0, 0, -3, 0, instance, std::ptr::null());
            let mut data = icon_data(window);
            data.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            data.callback = CALLBACK;
            data.icon = icon;
            copy_into(&mut data.tip, "MSG test");
            let added = Shell_NotifyIconW(NIM_ADD, &mut data);
            println!("instance {instance} icon {icon} class {atom} window {window} added {added} error {}", std::io::Error::last_os_error());
            let mut gone = icon_data(window);
            println!("deleted {}", Shell_NotifyIconW(NIM_DELETE, &mut gone));
            DestroyWindow(window);
        }
    }

    #[test]
    fn the_icon_data_is_as_windows_has_it() {
        // NOTIFYICONDATAW on 64-bit Windows.
        assert_eq!(std::mem::size_of::<super::IconData>(), 976);
        let mut tip = [1u16; 4];
        super::copy_into(&mut tip, "MSG tray");
        assert_eq!(tip, [77, 83, 71, 0]);
    }
}
