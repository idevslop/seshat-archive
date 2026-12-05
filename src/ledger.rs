use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerStatus {
    Started,
    Downloaded,
    Converted,
    Failed,
    Dismissed,
}

impl LedgerStatus {
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Started => "Started",
            Self::Downloaded => "Downloaded",
            Self::Converted => "Converted",
            Self::Failed => "Failed",
            Self::Dismissed => "Dismissed",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CauseLink {
    pub row_id: String,
    pub link_author: String,
    pub linked_at: u64,
    pub source_row_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: String,
    pub url: String,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub status: LedgerStatus,
    pub convert: bool,
    pub message: String,
    pub at: u64,
    #[serde(default)]
    pub producer: String,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub prev_hash: String,
    #[serde(default)]
    pub caused_by: Option<CauseLink>,
}

#[derive(Clone, Debug)]
pub struct DownloadLedger {
    path: PathBuf,
    entries: Vec<LedgerEntry>,
    last_hash: String,
    next_seq: u64,
    producer: String,
    attention_cache: RefCell<Option<Rc<Vec<LedgerEntry>>>>,
    attempt_cache: RefCell<Option<Rc<HashMap<String, usize>>>>,
}

impl DownloadLedger {
    pub fn load() -> Self {
        let path = ledger_path();
        let producer = format!("seshat-{}", std::process::id());
        let mut entries = Vec::new();
        let mut last_hash = String::new();
        let mut next_seq = 1;
        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<LedgerEntry>(line) {
                    Ok(entry) => {
                        next_seq = next_seq.max(entry.seq.saturating_add(1));
                        last_hash = hash_line(line);
                        entries.push(entry);
                    }
                    Err(_) => {
                        // A malformed line is a visible gap in the chain, not something
                        // to silently repair during load.
                    }
                }
            }
        }
        Self {
            path,
            entries,
            last_hash,
            next_seq,
            producer,
            attention_cache: RefCell::new(None),
            attempt_cache: RefCell::new(None),
        }
    }

    pub fn start(&mut self, url: &str, convert: bool) -> String {
        self.start_caused(url, convert, None)
    }

    pub fn start_caused(
        &mut self,
        url: &str,
        convert: bool,
        caused_by: Option<CauseLink>,
    ) -> String {
        let id = new_id();
        self.record(LedgerEntry {
            id: id.clone(),
            url: url.to_owned(),
            channel_id: None,
            channel_name: None,
            status: LedgerStatus::Started,
            convert,
            message: "Queued".to_owned(),
            at: now(),
            producer: String::new(),
            seq: 0,
            prev_hash: String::new(),
            caused_by,
        });
        id
    }

    pub fn finish(
        &mut self,
        id: &str,
        url: &str,
        channel_id: Option<String>,
        channel_name: Option<String>,
        convert: bool,
        status: LedgerStatus,
        message: impl Into<String>,
    ) {
        let caused_by = self
            .entries
            .iter()
            .rev()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.caused_by.clone());
        self.record(LedgerEntry {
            id: id.to_owned(),
            url: url.to_owned(),
            channel_id,
            channel_name,
            status,
            convert,
            message: message.into(),
            at: now(),
            producer: String::new(),
            seq: 0,
            prev_hash: String::new(),
            caused_by,
        });
    }

    pub fn record(&mut self, mut entry: LedgerEntry) {
        self.assign_chain_fields(&mut entry);
        let line = serde_json::to_string(&entry).ok();
        let mut written = false;
        if let Some(line) = &line {
            if let Some(parent) = self.path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
            {
                if writeln!(file, "{line}").is_ok() {
                    written = true;
                }
            }
        }
        if written {
            if let Some(line) = &line {
                self.last_hash = hash_line(line);
            }
        }
        self.entries.push(entry);
        self.next_seq += 1;
        *self.attention_cache.borrow_mut() = None;
        *self.attempt_cache.borrow_mut() = None;
    }

    fn assign_chain_fields(&self, entry: &mut LedgerEntry) {
        if entry.producer.is_empty() {
            entry.producer = self.producer.clone();
        }
        if entry.seq == 0 {
            entry.seq = self.next_seq;
        }
        if entry.prev_hash.is_empty() {
            entry.prev_hash = self.last_hash.clone();
        }
    }

    pub fn cause_for(&self, row_id: &str, link_author: &str) -> Option<CauseLink> {
        let entry = self.entries.iter().find(|entry| entry.id == row_id)?;
        let source_row_hash = serde_json::to_string(entry)
            .ok()
            .map(|line| hash_line(&line))
            .unwrap_or_default();
        Some(CauseLink {
            row_id: row_id.to_owned(),
            link_author: link_author.to_owned(),
            linked_at: now(),
            source_row_hash,
        })
    }

    pub fn recent(&self, limit: usize) -> Vec<LedgerEntry> {
        self.entries.iter().rev().take(limit).cloned().collect()
    }

    pub fn latest_per_url(&self) -> Vec<LedgerEntry> {
        let mut latest: HashMap<&str, &LedgerEntry> = HashMap::new();
        for entry in &self.entries {
            latest.insert(entry.url.as_str(), entry);
        }
        let mut result = latest.into_values().cloned().collect::<Vec<_>>();
        result.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| b.at.cmp(&a.at)));
        result
    }

    pub fn attention(&self) -> Rc<Vec<LedgerEntry>> {
        if let Some(cache) = self.attention_cache.borrow().as_ref() {
            return cache.clone();
        }
        let mut result = self
            .latest_per_url()
            .into_iter()
            .filter(|entry| entry.status.is_failure())
            .collect::<Vec<_>>();
        result.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| b.at.cmp(&a.at)));
        let cache = Rc::new(result);
        *self.attention_cache.borrow_mut() = Some(cache.clone());
        cache
    }

    pub fn last_status(&self, status: LedgerStatus) -> Option<LedgerEntry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.status == status)
            .cloned()
    }

    pub fn attempts_for_url(&self, url: &str) -> usize {
        if let Some(cache) = self.attempt_cache.borrow().as_ref() {
            return cache.get(url).copied().unwrap_or(0);
        }
        let mut started: HashMap<String, usize> = HashMap::new();
        let mut total: HashMap<String, usize> = HashMap::new();
        for entry in &self.entries {
            *total.entry(entry.url.clone()).or_default() += 1;
            if entry.status == LedgerStatus::Started {
                *started.entry(entry.url.clone()).or_default() += 1;
            }
        }
        for (url, count) in total {
            started.entry(url).or_insert(count);
        }
        let cache = Rc::new(started);
        *self.attempt_cache.borrow_mut() = Some(cache.clone());
        cache.get(url).copied().unwrap_or(0)
    }

    pub fn last_success_for_channel(&self, channel_id: &str) -> Option<LedgerEntry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| {
                entry.channel_id.as_deref() == Some(channel_id)
                    && matches!(
                        entry.status,
                        LedgerStatus::Downloaded | LedgerStatus::Converted
                    )
            })
            .cloned()
    }

    pub fn failure_count(&self) -> usize {
        self.attention().len()
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn last_seq(&self) -> u64 {
        self.entries.last().map(|entry| entry.seq).unwrap_or(0)
    }

    pub fn dismiss(&mut self, url: &str) {
        let latest = self
            .entries
            .iter()
            .rev()
            .find(|entry| entry.url == url)
            .cloned();
        let (channel_id, channel_name, convert) = latest
            .map(|entry| (entry.channel_id, entry.channel_name, entry.convert))
            .unwrap_or((None, None, false));
        self.finish(
            &new_id(),
            url,
            channel_id,
            channel_name,
            convert,
            LedgerStatus::Dismissed,
            "Dismissed from the attention queue",
        );
    }
}

fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{nanos}-{sequence}")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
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

fn ledger_path() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        PathBuf::from(app_data)
            .join("SeshatArchive")
            .join("downloads.jsonl")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("downloads.jsonl")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ledger(name: &str) -> DownloadLedger {
        let path = std::env::temp_dir().join(format!(
            "seshat-ledger-test-{name}-{}.jsonl",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        DownloadLedger {
            path,
            entries: Vec::new(),
            last_hash: String::new(),
            next_seq: 1,
            producer: format!("test-{}", std::process::id()),
            attention_cache: RefCell::new(None),
            attempt_cache: RefCell::new(None),
        }
    }

    #[test]
    fn failures_surface_and_dismissal_clears_attention() {
        let mut ledger = test_ledger("attention");
        let id = ledger.start("https://patreon.com/posts/1", true);
        ledger.finish(
            &id,
            "https://patreon.com/posts/1",
            Some("channel".to_owned()),
            Some("Channel".to_owned()),
            true,
            LedgerStatus::Failed,
            "download failed",
        );
        assert_eq!(ledger.failure_count(), 1);
        ledger.dismiss("https://patreon.com/posts/1");
        assert_eq!(ledger.failure_count(), 0);
        assert_eq!(ledger.entry_count(), 3);
        let _ = fs::remove_file(&ledger.path);
    }

    #[test]
    fn later_success_replaces_an_earlier_failure_for_the_same_url() {
        let mut ledger = test_ledger("retry");
        let url = "https://patreon.com/posts/2";
        let id = ledger.start(url, false);
        ledger.finish(&id, url, None, None, false, LedgerStatus::Failed, "failed");
        let id = ledger.start(url, false);
        ledger.finish(&id, url, None, None, false, LedgerStatus::Downloaded, "ok");
        assert_eq!(ledger.failure_count(), 0);
        assert_eq!(ledger.latest_per_url().len(), 1);
        let _ = fs::remove_file(&ledger.path);
    }

    #[test]
    fn retries_carry_a_witnessed_cause_and_a_monotonic_chain() {
        let mut ledger = test_ledger("cause");
        let url = "https://patreon.com/posts/3";
        let first = ledger.start(url, false);
        ledger.finish(
            &first,
            url,
            None,
            None,
            false,
            LedgerStatus::Failed,
            "failed",
        );
        let cause = ledger
            .cause_for(&first, "retry-handler")
            .expect("cause link");
        assert_eq!(cause.source_row_hash.len(), 64);
        let retry = ledger.start_caused(url, false, Some(cause.clone()));
        assert_eq!(ledger.attempts_for_url(url), 2);
        let retry_entry = ledger
            .entries
            .iter()
            .find(|entry| entry.id == retry)
            .unwrap();
        assert_eq!(retry_entry.seq, 3);
        assert_eq!(retry_entry.caused_by.as_ref().unwrap().row_id, first);
        assert!(!retry_entry.prev_hash.is_empty());
        let _ = fs::remove_file(&ledger.path);
    }
}
