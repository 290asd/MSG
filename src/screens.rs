// Beta (130): the screens, from Windows, so the mosaic's own window can go onto another screen than MSG's. egui
// places a new window in logical pixels, which go wrong between screens of different scaling; these are pixels.

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplayMonitors(hdc: isize, clip: *const Rect, callback: unsafe extern "system" fn(isize, isize, *mut Rect, isize) -> i32, data: isize) -> i32;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn MonitorFromWindow(window: isize, flags: u32) -> isize;
    fn EnumWindows(callback: unsafe extern "system" fn(isize, isize) -> i32, data: isize) -> i32;
    fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    fn GetWindowTextW(window: isize, text: *mut u16, max: i32) -> i32;
    fn SetWindowPos(window: isize, after: isize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, data: *mut std::ffi::c_void, ini: u32) -> i32;
}

/// Beta (123): this file as the desktop's wallpaper, kept for the next sign-in too.
pub fn set_wallpaper(file: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    let mut path: Vec<u16> = file.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SPI_SETDESKWALLPAPER, saved and told to the other programs (SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE).
    if unsafe { SystemParametersInfoW(0x14, 0, path.as_mut_ptr().cast(), 0x3) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

const MONITOR_DEFAULTTONEAREST: u32 = 2;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;

/// This program's window called `title`, once Windows has it.
pub fn find(title: &str) -> Option<isize> {
    struct Search {
        title: Vec<u16>,
        process: u32,
        found: isize,
    }
    unsafe extern "system" fn each(window: isize, data: isize) -> i32 {
        let search = unsafe { &mut *(data as *mut Search) };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        let mut text = [0u16; 128];
        let length = if process == search.process { unsafe { GetWindowTextW(window, text.as_mut_ptr(), 128) } } else { 0 };
        if length > 0 && text[..length as usize] == search.title[..] {
            search.found = window;
            return 0;
        }
        1
    }
    let mut search = Search { title: title.encode_utf16().collect(), process: std::process::id(), found: 0 };
    unsafe { EnumWindows(each, &mut search as *mut Search as isize) };
    (search.found != 0).then_some(search.found)
}

/// Fills the work area (the screen without its taskbar) of a screen other than `beside`'s with `window`.
/// False when there is only one screen.
pub fn to_another(window: isize, beside: Option<isize>) -> bool {
    unsafe extern "system" fn each(monitor: isize, _: isize, _: *mut Rect, data: isize) -> i32 {
        unsafe { (*(data as *mut Vec<isize>)).push(monitor) };
        1
    }
    let mut monitors: Vec<isize> = vec![];
    unsafe { EnumDisplayMonitors(0, std::ptr::null(), each, &mut monitors as *mut Vec<isize> as isize) };
    let own = beside.map_or(0, |w| unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) });
    let Some(other) = monitors.into_iter().find(|m| *m != own) else { return false };
    let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, ..Default::default() };
    if unsafe { GetMonitorInfoW(other, &mut info) } == 0 {
        return false;
    }
    let r = info.work;
    unsafe { SetWindowPos(window, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) != 0 }
}
