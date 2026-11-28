// API keys sealed with Windows' DPAPI (`encryptKeys`, off unless the user turns it on): only this Windows user on
// this computer can open them. Store::get opens them, App::set seals them.
use std::ffi::c_void;

#[repr(C)]
struct Blob {
    len: u32,
    data: *mut u8,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(data_in: *const Blob, description: *const u16, entropy: *const Blob, reserved: *const c_void, prompt: *const c_void, flags: u32, data_out: *mut Blob) -> i32;
    fn CryptUnprotectData(data_in: *const Blob, description: *mut *mut u16, entropy: *const Blob, reserved: *const c_void, prompt: *const c_void, flags: u32, data_out: *mut Blob) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

const UI_FORBIDDEN: u32 = 1;
/// A sealed value in settings.json: this and the sealed bytes in hex.
pub const PREFIX: &str = "dpapi:";

fn dpapi(input: &[u8], seal: bool) -> Option<Vec<u8>> {
    let blob = Blob { len: input.len() as u32, data: input.as_ptr() as *mut u8 };
    let mut out = Blob { len: 0, data: std::ptr::null_mut() };
    let (none, no_text): (*const c_void, *mut *mut u16) = (std::ptr::null(), std::ptr::null_mut());
    let ok = unsafe {
        if seal {
            CryptProtectData(&blob, none.cast(), none.cast(), none, none, UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&blob, no_text, none.cast(), none, none, UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 || out.data.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.data, out.len as usize) }.to_vec();
    unsafe { LocalFree(out.data.cast()) };
    Some(bytes)
}

/// The sealed form of `text`, or the text itself if sealing fails.
pub fn seal(text: &str) -> String {
    dpapi(text.as_bytes(), true).map_or_else(|| text.to_string(), |bytes| PREFIX.to_string() + &bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// The text of a sealed value (anything else as it is); empty when this user can't open it (another computer or
/// account), so the key just looks unset.
pub fn open(value: &str) -> String {
    let Some(hex) = value.strip_prefix(PREFIX) else { return value.to_string() };
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
    bytes.and_then(|b| dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_sealed_key_opens_and_only_for_this_user() {
        let sealed = super::seal("abc123");
        assert!(sealed.starts_with(super::PREFIX) && !sealed.contains("abc123"));
        assert_eq!(super::open(&sealed), "abc123");
        assert_eq!(super::open("plain"), "plain");
        assert_eq!(super::open("dpapi:00ff"), "");
    }
}
