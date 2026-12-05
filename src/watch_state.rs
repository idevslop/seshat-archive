use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_HISTORY: usize = 500;

#[derive(Clone, Debug, Default)]
struct Entry {
    post_id: String,
    bookmarked_at: Option<u64>,
    bookmarked_by: Option<String>,
    last_viewed_at: Option<u64>,
    position: f64,
    duration: f64,
    progress_by: Option<String>,
    progress_at: Option<u64>,
    progress_journaled_at: Option<u64>,
}

pub struct WatchState {
    entries: HashMap<String, Entry>,
    journal_seq: u64,
    journal_hash: String,
}

impl WatchState {
    pub fn load() -> Self {
        let (journal_seq, journal_hash) = journal_chain();
        let Ok(text) = fs::read_to_string(state_path()) else {
            return Self {
                entries: HashMap::new(),
                journal_seq,
                journal_hash,
            };
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Self {
                entries: HashMap::new(),
                journal_seq,
                journal_hash,
            };
        };
        let mut entries = HashMap::new();
        for item in value
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(post_id) = item.get("post_id").and_then(Value::as_str) else {
                continue;
            };
            let bookmarked_at = item.get("bookmarked_at").and_then(Value::as_u64);
            let last_viewed_at = item.get("last_viewed_at").and_then(Value::as_u64);
            if bookmarked_at.is_none() && last_viewed_at.is_none() {
                continue;
            }
            entries.insert(
                post_id.to_owned(),
                Entry {
                    post_id: post_id.to_owned(),
                    bookmarked_at,
                    bookmarked_by: item
                        .get("bookmarked_by")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    last_viewed_at,
                    position: item.get("position").and_then(Value::as_f64).unwrap_or(0.0),
                    duration: item.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                    progress_by: item
                        .get("progress_by")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    progress_at: item.get("progress_at").and_then(Value::as_u64),
                    progress_journaled_at: item
                        .get("progress_journaled_at")
                        .and_then(Value::as_u64),
                },
            );
        }
        let mut state = Self {
            entries,
            journal_seq,
            journal_hash,
        };
        state.prune();
        state
    }

    pub fn save(&self) {
        let path = state_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut entries = self.entries.values().collect::<Vec<_>>();
        entries.sort_by(|a, b| a.post_id.cmp(&b.post_id));
        let payload = json!({
            "version": 2,
            "entries": entries
                .into_iter()
                .map(|entry| {
                    json!({
                        "post_id": entry.post_id,
                        "bookmarked_at": entry.bookmarked_at,
                        "bookmarked_by": entry.bookmarked_by,
                        "last_viewed_at": entry.last_viewed_at,
                        "position": entry.position,
                        "duration": entry.duration,
                        "progress_by": entry.progress_by,
                        "progress_at": entry.progress_at,
                        "progress_journaled_at": entry.progress_journaled_at,
                    })
                })
                .collect::<Vec<_>>(),
        });
        if let Ok(text) = serde_json::to_string_pretty(&payload) {
            let _ = fs::write(path, text);
        }
    }

    pub fn is_bookmarked(&self, post_id: &str) -> bool {
        self.entries
            .get(post_id)
            .is_some_and(|entry| entry.bookmarked_at.is_some())
    }

    pub fn toggle_bookmark(&mut self, post_id: &str) -> bool {
        let now = now_unix();
        let active = {
            let entry = self.entries.entry(post_id.to_owned()).or_default();
            entry.post_id = post_id.to_owned();
            if entry.bookmarked_at.is_some() {
                entry.bookmarked_at = None;
                entry.bookmarked_by = None;
                false
            } else {
                entry.bookmarked_at = Some(now);
                entry.bookmarked_by = Some("human".to_owned());
                true
            }
        };
        if let Some(entry) = self.entries.get(post_id) {
            if entry.bookmarked_at.is_none() && entry.last_viewed_at.is_none() {
                self.entries.remove(post_id);
            }
        }
        self.append_event("bookmark", post_id, "human", json!(active));
        active
    }

    pub fn record_view(&mut self, post_id: &str) {
        let now = now_unix();
        let entry = self.entries.entry(post_id.to_owned()).or_default();
        entry.post_id = post_id.to_owned();
        entry.last_viewed_at = Some(now);
        self.prune();
    }

    pub fn update_progress(&mut self, post_id: &str, position: f64, duration: f64) {
        if !position.is_finite() || !duration.is_finite() || duration <= 0.0 {
            return;
        }
        let position = position.clamp(0.0, duration);
        let position = if position >= duration - 0.5 {
            duration
        } else {
            position
        };
        let now = now_unix();
        let journal = {
            let entry = self.entries.entry(post_id.to_owned()).or_default();
            entry.post_id = post_id.to_owned();
            entry.position = position;
            entry.duration = duration;
            entry.progress_by = Some("player".to_owned());
            entry.progress_at = Some(now);
            let journal = entry
                .progress_journaled_at
                .map_or(true, |last| now.saturating_sub(last) >= 60);
            if journal {
                entry.progress_journaled_at = Some(now);
            }
            journal
        };
        if journal {
            self.append_event(
                "progress",
                post_id,
                "player",
                json!({ "position": position, "duration": duration }),
            );
        }
    }

    pub fn progress(&self, post_id: &str) -> Option<f32> {
        let entry = self.entries.get(post_id)?;
        if entry.duration <= 0.0 {
            return None;
        }
        let fraction = (entry.position / entry.duration).clamp(0.0, 1.0);
        (fraction > 0.005).then_some(fraction as f32)
    }

    pub fn resume_position(&self, post_id: &str) -> Option<f64> {
        let entry = self.entries.get(post_id)?;
        if entry.duration <= 0.0 || entry.position <= 5.0 {
            return None;
        }
        if entry.position >= entry.duration - 5.0 {
            return None;
        }
        Some(entry.position)
    }

    pub fn continue_watching_ids(&self) -> Vec<String> {
        let mut entries = self
            .entries
            .values()
            .filter(|entry| {
                entry.duration > 0.0
                    && entry.position > 5.0
                    && entry.position < entry.duration - 5.0
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| {
            b.last_viewed_at
                .cmp(&a.last_viewed_at)
                .then_with(|| b.post_id.cmp(&a.post_id))
        });
        entries
            .into_iter()
            .take(8)
            .map(|entry| entry.post_id.clone())
            .collect()
    }

    pub fn clear_history(&mut self) {
        for entry in self.entries.values_mut() {
            entry.last_viewed_at = None;
            entry.position = 0.0;
            entry.duration = 0.0;
            entry.progress_by = None;
            entry.progress_at = None;
        }
        self.entries
            .retain(|_, entry| entry.bookmarked_at.is_some());
        self.append_event("clear_history", "", "human", json!(true));
    }

    pub fn dismiss_continue(&mut self, post_id: &str) {
        if let Some(entry) = self.entries.get_mut(post_id) {
            entry.position = 0.0;
            entry.duration = 0.0;
            entry.progress_by = None;
            entry.progress_at = None;
            if entry.bookmarked_at.is_none() && entry.last_viewed_at.is_none() {
                self.entries.remove(post_id);
            }
        }
        self.append_event("dismiss_progress", post_id, "human", json!(true));
    }

    pub fn history_ids(&self) -> Vec<String> {
        let mut entries = self
            .entries
            .values()
            .filter(|entry| entry.last_viewed_at.is_some())
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| {
            b.last_viewed_at
                .cmp(&a.last_viewed_at)
                .then_with(|| b.post_id.cmp(&a.post_id))
        });
        entries
            .into_iter()
            .map(|entry| entry.post_id.clone())
            .collect()
    }

    pub fn bookmark_ids(&self) -> Vec<String> {
        let mut entries = self
            .entries
            .values()
            .filter(|entry| entry.bookmarked_at.is_some())
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| {
            b.bookmarked_at
                .cmp(&a.bookmarked_at)
                .then_with(|| b.last_viewed_at.cmp(&a.last_viewed_at))
                .then_with(|| b.post_id.cmp(&a.post_id))
        });
        entries
            .into_iter()
            .map(|entry| entry.post_id.clone())
            .collect()
    }

    fn append_event(&mut self, kind: &str, post_id: &str, principal: &str, value: Value) {
        let path = journal_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let event = json!({
            "at": now_unix(),
            "kind": kind,
            "post_id": post_id,
            "principal": principal,
            "seq": self.journal_seq,
            "prev_hash": self.journal_hash,
            "attestation": "self_attested",
            "value": value,
        });
        if let Ok(line) = serde_json::to_string(&event) {
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                if writeln!(file, "{line}").is_ok() {
                    self.journal_hash = hash_line(&line);
                    self.journal_seq += 1;
                }
            }
        }
    }

    fn prune(&mut self) {
        let mut history = self
            .entries
            .values()
            .filter_map(|entry| {
                entry
                    .last_viewed_at
                    .map(|time| (entry.post_id.clone(), time))
            })
            .collect::<Vec<_>>();
        history.sort_by(|a, b| b.1.cmp(&a.1));
        let recent = history
            .into_iter()
            .take(MAX_HISTORY)
            .map(|(post_id, _)| post_id)
            .collect::<HashSet<_>>();
        self.entries
            .retain(|post_id, entry| entry.bookmarked_at.is_some() || recent.contains(post_id));
    }
}

impl Default for WatchState {
    fn default() -> Self {
        let (journal_seq, journal_hash) = journal_chain();
        Self {
            entries: HashMap::new(),
            journal_seq,
            journal_hash,
        }
    }
}

fn state_path() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        PathBuf::from(app_data)
            .join("SeshatArchive")
            .join("library-state.json")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("library-state.json")
    }
}

fn journal_path() -> PathBuf {
    state_path().with_file_name("library-state.jsonl")
}

fn journal_chain() -> (u64, String) {
    let mut seq = 1;
    let mut last_hash = String::new();
    let Ok(text) = fs::read_to_string(journal_path()) else {
        return (seq, last_hash);
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            if let Some(event_seq) = value.get("seq").and_then(Value::as_u64) {
                seq = seq.max(event_seq.saturating_add(1));
            }
            last_hash = hash_line(line);
        }
    }
    (seq, last_hash)
}

fn hash_line(line: &str) -> String {
    let digest = Sha256::digest(line.as_bytes());
    let mut output = String::with_capacity(digest.len() * 2);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_clamped_and_completed_videos_finish_the_bar() {
        let mut state = WatchState::default();
        state.update_progress("post", 5.0, 10.0);
        assert_eq!(state.progress("post"), Some(0.5));
        state.update_progress("post", 12.0, 10.0);
        assert_eq!(state.progress("post"), Some(1.0));
        state.update_progress("post", 9.8, 10.0);
        assert_eq!(state.progress("post"), Some(1.0));
    }

    #[test]
    fn dismiss_continue_clears_progress_but_keeps_history() {
        let mut state = WatchState::default();
        state.record_view("post");
        state.update_progress("post", 10.0, 30.0);
        assert_eq!(state.continue_watching_ids(), vec!["post".to_owned()]);
        state.dismiss_continue("post");
        assert!(state.continue_watching_ids().is_empty());
        assert!(state.history_ids().contains(&"post".to_owned()));
        assert_eq!(state.progress("post"), None);
    }

    #[test]
    fn clear_history_resets_progress_and_keeps_bookmarks() {
        let mut state = WatchState::default();
        state.record_view("post");
        state.update_progress("post", 5.0, 10.0);
        state.toggle_bookmark("post");
        state.clear_history();
        assert!(state.history_ids().is_empty());
        assert!(state.is_bookmarked("post"));
        assert_eq!(state.progress("post"), None);
    }
}
