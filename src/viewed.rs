// Beta (55, 56): the posts looked at in the slideshow, kept in the local data folder, not in settings.json or its
// backups: their keys (seen, for the mosaics), and the last ones themselves (the history).
use super::slide::Slide;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

const SEEN_MAX: usize = 20_000;
const HISTORY_MAX: usize = 300;

#[derive(Default, Serialize, Deserialize)]
pub struct Viewed {
    /// Oldest first.
    seen: Vec<String>,
    /// Oldest first.
    history: Vec<Slide>,
    #[serde(skip)]
    set: HashSet<String>,
}

fn path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("MSG").join("viewed.json")
}

impl Viewed {
    pub fn load() -> Viewed {
        let mut viewed: Viewed = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        viewed.set = viewed.seen.iter().cloned().collect();
        viewed
    }

    /// Written beside and then put in place, so a cut-short write never loses the last one.
    pub fn save(&self) {
        let (path, Ok(bytes)) = (path(), serde_json::to_vec(self)) else { return };
        let part = path.with_extension("part");
        if path.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::write(&part, bytes).is_ok() {
            let _ = std::fs::rename(&part, &path);
        }
    }

    pub fn has_seen(&self, key: &str) -> bool {
        self.set.contains(key)
    }

    /// `slide` (its key `key`) was looked at now: seen, and the newest in the history.
    pub fn add(&mut self, key: String, slide: &Slide) {
        if self.set.insert(key.clone()) {
            self.seen.push(key);
            let extra = self.seen.len().saturating_sub(SEEN_MAX);
            for old in self.seen.drain(..extra) {
                self.set.remove(&old);
            }
        }
        self.history.retain(|s| s.site_id != slide.site_id || s.id != slide.id);
        self.history.push(slide.clone());
        let extra = self.history.len().saturating_sub(HISTORY_MAX);
        self.history.drain(..extra);
    }

    /// Newest first.
    pub fn history(&self) -> Vec<Slide> {
        self.history.iter().rev().cloned().collect()
    }

    pub fn clear(&mut self) {
        *self = Viewed::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_and_the_history() {
        let slide = |id: u64| Slide { site_id: "E621".into(), id: serde_json::Value::from(id), ..Default::default() };
        let mut viewed = Viewed::default();
        viewed.add("E621/1".into(), &slide(1));
        viewed.add("E621/2".into(), &slide(2));
        viewed.add("E621/1".into(), &slide(1));
        assert!(viewed.has_seen("E621/1") && viewed.has_seen("E621/2") && !viewed.has_seen("E621/3"));
        // Looked at again, it is the newest, and once.
        assert_eq!(viewed.history().iter().map(|s| s.id.as_u64().unwrap()).collect::<Vec<_>>(), [1, 2]);
        for n in 0..(SEEN_MAX as u64 + 5) {
            viewed.add(format!("E621/x{n}"), &slide(1000 + n));
        }
        assert!(!viewed.has_seen("E621/1") && viewed.seen.len() == SEEN_MAX && viewed.history.len() == HISTORY_MAX);
    }
}
