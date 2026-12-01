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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(hex: &str) -> Option<Vec<u8>> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect()
}

/// The sealed form of `text`, or the text itself if sealing fails.
pub fn seal(text: &str) -> String {
    dpapi(text.as_bytes(), true).map_or_else(|| text.to_string(), |bytes| PREFIX.to_string() + &hex(&bytes))
}

/// The text of a sealed value (anything else as it is); empty when this user can't open it (another computer or
/// account), so the key just looks unset.
pub fn open(value: &str) -> String {
    let Some(hex) = value.strip_prefix(PREFIX) else { return value.to_string() };
    unhex(hex).and_then(|b| dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
}

/// Beta (115): PBKDF2-HMAC-SHA256 rounds for the PIN, so a copied settings.json doesn't give it away at once.
const PIN_ROUNDS: std::num::NonZeroU32 = std::num::NonZeroU32::new(100_000).unwrap();

/// Beta (115): the PIN as settings.json keeps it (`pinLock`): "pbkdf2:<salt>:<hash>", in hex.
pub fn pin_hash(pin: &str) -> String {
    let mut salt = [0; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut salt).expect("the system's random numbers");
    let mut hash = [0; 32];
    ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, PIN_ROUNDS, &salt, pin.as_bytes(), &mut hash);
    format!("pbkdf2:{}:{}", hex(&salt), hex(&hash))
}

pub fn pin_matches(pin: &str, saved: &str) -> bool {
    let mut parts = saved.split(':');
    let (Some("pbkdf2"), Some(Some(salt)), Some(Some(hash))) = (parts.next(), parts.next().map(unhex), parts.next().map(unhex)) else { return false };
    ring::pbkdf2::verify(ring::pbkdf2::PBKDF2_HMAC_SHA256, PIN_ROUNDS, &salt, pin.as_bytes(), &hash).is_ok()
}

/// The backups' own encryption (`backupEncrypt`): AES-128-GCM with a key the user writes down. A file starts with
/// this, then the nonce, then the sealed bytes with their tag.
const MAGIC: &[u8] = b"MSGENC1\n";

pub fn new_key() -> [u8; 16] {
    let mut key = [0; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut key).expect("the system's random numbers");
    key
}

pub fn encrypt(key: &[u8; 16], plain: &[u8]) -> Vec<u8> {
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM, NONCE_LEN};
    let mut nonce = [0; NONCE_LEN];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut nonce).expect("the system's random numbers");
    let mut data = plain.to_vec();
    LessSafeKey::new(UnboundKey::new(&AES_128_GCM, key).expect("a 16-byte key"))
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(MAGIC), &mut data)
        .expect("sealing in memory");
    [MAGIC, &nonce, &data].concat()
}

/// None for a wrong key or a file that isn't one of these (or was changed).
pub fn decrypt(key: &[u8; 16], file: &[u8]) -> Option<Vec<u8>> {
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM, NONCE_LEN};
    let rest = file.strip_prefix(MAGIC)?;
    let (nonce, data) = rest.split_at_checked(NONCE_LEN)?;
    let mut data = data.to_vec();
    let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, key).ok()?);
    Some(key.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::from(MAGIC), &mut data).ok()?.to_vec())
}

pub fn is_encrypted(file: &[u8]) -> bool {
    file.starts_with(MAGIC)
}

/// The key as the user writes it down: "A1B2-C3D4-…" (eight groups).
pub fn key_text(key: &[u8; 16]) -> String {
    key.chunks(2).map(|pair| format!("{:02X}{:02X}", pair[0], pair[1])).collect::<Vec<_>>().join("-")
}

/// The key from what the user typed: any case, with or without the dashes and spaces.
pub fn parse_key(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0; 16];
    for (n, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[n * 2..n * 2 + 2], 16).ok()?;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_backup_opens_with_its_written_down_key_only() {
        let key = super::new_key();
        let file = super::encrypt(&key, b"{\"favorites\":1}");
        assert!(super::is_encrypted(&file) && !file.windows(9).any(|w| w == b"favorites"));
        let written = super::key_text(&key);
        assert_eq!(written.len(), 39);
        assert_eq!(super::parse_key(&written.to_lowercase().replace('-', " ")), Some(key));
        assert_eq!(super::decrypt(&key, &file).as_deref(), Some(&b"{\"favorites\":1}"[..]));
        assert_eq!(super::decrypt(&super::new_key(), &file), None);
        assert_eq!(super::parse_key("A1B2-XYZ"), None);
    }

    #[test]
    fn a_pin_matches_only_itself() {
        let saved = super::pin_hash("2468");
        assert!(saved.starts_with("pbkdf2:") && !saved.contains("2468") && saved != super::pin_hash("2468"));
        assert!(super::pin_matches("2468", &saved));
        assert!(!super::pin_matches("2469", &saved) && !super::pin_matches("2468", "") && !super::pin_matches("2468", "pbkdf2:zz:00"));
    }

    #[test]
    fn a_sealed_key_opens_and_only_for_this_user() {
        let sealed = super::seal("abc123");
        assert!(sealed.starts_with(super::PREFIX) && !sealed.contains("abc123"));
        assert_eq!(super::open(&sealed), "abc123");
        assert_eq!(super::open("plain"), "plain");
        assert_eq!(super::open("dpapi:00ff"), "");
    }
}
