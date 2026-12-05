use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::model::{Catalog, ImageSource, Post};

pub const TRANSFORM_COMMAND: &str = "ffmpeg -i <stream> -map 0:v:0? -map 0:a:0? -map 0:s:0? -c copy -c:s mov_text -movflags +faststart <output>";

fn unrecorded_reason() -> String {
    "unrecorded".to_owned()
}

fn self_attested() -> String {
    "self_attested".to_owned()
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct FileRecord {
    pub kind: String,
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub present: bool,
    pub hash: Option<String>,
    pub verified_at: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct TransformRecord {
    pub tool: String,
    pub command: String,
    pub completed_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct PostRecord {
    pub title: String,
    pub source_url: String,
    pub captured_at: u64,
    pub files: Vec<FileRecord>,
    pub transform: Option<TransformRecord>,
    pub verified_at: Option<u64>,
    #[serde(default)]
    pub expected_duration: f64,
    #[serde(default = "unrecorded_reason")]
    pub human_reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Manifest {
    pub version: u32,
    pub channel_id: String,
    pub updated_at: u64,
    #[serde(default = "self_attested")]
    pub attestation: String,
    pub posts: HashMap<String, PostRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct VerifyIssue {
    pub post_id: String,
    pub title: String,
    pub path: String,
    pub kind: String,
    pub problem: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct VerifyReport {
    pub checked: usize,
    pub ok: usize,
    pub missing: usize,
    pub size_changed: usize,
    pub hash_mismatch: usize,
    pub source_mismatch: usize,
    pub issues: Vec<VerifyIssue>,
    pub started_at: u64,
    pub finished_at: u64,
}

impl VerifyReport {
    pub fn has_issues(&self) -> bool {
        !self.issues.is_empty()
    }

    pub fn summary(&self) -> String {
        if self.issues.is_empty() {
            format!("{} files verified", self.checked)
        } else {
            format!(
                "{} checked: {} missing, {} size changes, {} hash mismatches, {} source mismatches",
                self.checked,
                self.missing,
                self.size_changed,
                self.hash_mismatch,
                self.source_mismatch
            )
        }
    }
}

pub enum VerifyEvent {
    Progress {
        checked: usize,
        total: usize,
        path: String,
    },
    Done {
        report: VerifyReport,
        store: ManifestStore,
    },
}

#[derive(Clone, Debug)]
pub struct ManifestStore {
    root: PathBuf,
    manifests: HashMap<String, Manifest>,
}

impl ManifestStore {
    pub fn new() -> Self {
        let root = if let Some(app_data) = std::env::var_os("APPDATA") {
            PathBuf::from(app_data)
                .join("SeshatArchive")
                .join("manifests")
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("manifests")
        };
        Self::with_root(root)
    }

    fn with_root(root: PathBuf) -> Self {
        let _ = fs::create_dir_all(&root);
        Self {
            root,
            manifests: HashMap::new(),
        }
    }

    pub fn post_record(&mut self, channel_id: &str, post_id: &str) -> Option<PostRecord> {
        self.load(channel_id).posts.get(post_id).cloned()
    }

    pub fn set_human_reason(&mut self, channel_id: &str, post_id: &str, reason: &str) -> bool {
        let mut manifest = self.load(channel_id);
        let Some(record) = manifest.posts.get_mut(post_id) else {
            return false;
        };
        let value = if reason.trim().is_empty() {
            "unrecorded".to_owned()
        } else {
            reason.trim().to_owned()
        };
        if record.human_reason == value {
            return true;
        }
        record.human_reason = value;
        manifest.updated_at = now();
        self.save_manifest(channel_id, &manifest);
        true
    }

    pub fn sync_catalog(&mut self, catalog: &Catalog) {
        for channel in &catalog.channels {
            let mut manifest = self.load(&channel.id);
            let mut changed = false;
            for post in catalog
                .posts
                .iter()
                .filter(|post| post.channel_id == channel.id)
            {
                let sources = post_sources(post);
                let captured_at = sources
                    .iter()
                    .find_map(|(_, path)| modified(path))
                    .unwrap_or_else(now);
                let record = manifest.posts.entry(post.id.clone()).or_insert_with(|| {
                    changed = true;
                    PostRecord {
                        title: post.title.clone(),
                        source_url: post.patreon_url.clone(),
                        captured_at,
                        files: Vec::new(),
                        transform: None,
                        verified_at: None,
                        expected_duration: post.duration,
                        human_reason: unrecorded_reason(),
                    }
                });
                if record.title != post.title {
                    record.title = post.title.clone();
                    changed = true;
                }
                if record.source_url != post.patreon_url {
                    record.source_url = post.patreon_url.clone();
                    changed = true;
                }
                if post.duration > 0.0 && (record.expected_duration - post.duration).abs() > 0.5 {
                    record.expected_duration = post.duration;
                    changed = true;
                }
                let mut seen = HashSet::new();
                for (kind, path) in sources {
                    let path_label = path.to_string_lossy().into_owned();
                    if seen.contains(&path_label) {
                        continue;
                    }
                    let Some(metadata) = fs::metadata(&path).ok() else {
                        continue;
                    };
                    seen.insert(path_label.clone());
                    let size = metadata.len();
                    let modified = metadata
                        .modified()
                        .ok()
                        .and_then(to_unix)
                        .unwrap_or_else(now);
                    if let Some(file) = record.files.iter_mut().find(|file| file.path == path_label)
                    {
                        if !file.present {
                            file.present = true;
                            changed = true;
                        }
                        if file.size != size || file.modified != modified {
                            file.size = size;
                            file.modified = modified;
                            file.hash = None;
                            file.verified_at = None;
                            changed = true;
                        }
                        if file.kind != kind {
                            file.kind = kind.to_owned();
                            changed = true;
                        }
                    } else {
                        record.files.push(FileRecord {
                            kind: kind.to_owned(),
                            path: path_label,
                            size,
                            modified,
                            present: true,
                            hash: None,
                            verified_at: None,
                        });
                        changed = true;
                    }
                }
                for file in record.files.iter_mut() {
                    if file.present && !seen.contains(&file.path) {
                        file.present = false;
                        changed = true;
                    }
                }
            }
            if changed {
                manifest.updated_at = now();
                self.save_manifest(&channel.id, &manifest);
            }
        }
    }

    pub fn note_conversion(
        &mut self,
        catalog: &Catalog,
        channel_id: &str,
        since: u64,
        command: &str,
    ) {
        let mut manifest = self.load(channel_id);
        let mut changed = false;
        for post in catalog
            .posts
            .iter()
            .filter(|post| post.channel_id == channel_id)
        {
            let Some(record) = manifest.posts.get_mut(&post.id) else {
                continue;
            };
            if record
                .files
                .iter()
                .any(|file| file.kind == "video" && file.present && file.modified >= since)
            {
                record.transform = Some(TransformRecord {
                    tool: "FFmpeg".to_owned(),
                    command: command.to_owned(),
                    completed_at: now(),
                });
                changed = true;
            }
        }
        if changed {
            manifest.updated_at = now();
            self.save_manifest(channel_id, &manifest);
        }
    }

    pub fn verify(
        &mut self,
        catalog: &Catalog,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> VerifyReport {
        let started_at = now();
        let mut report = VerifyReport {
            started_at,
            ..Default::default()
        };
        let mut checked = 0;
        let mut total = 0;

        for channel in &catalog.channels {
            let manifest = self.load(&channel.id);
            for post in catalog
                .posts
                .iter()
                .filter(|post| post.channel_id == channel.id)
            {
                if let Some(record) = manifest.posts.get(&post.id) {
                    total += record.files.len();
                }
            }
        }

        for channel in &catalog.channels {
            let mut manifest = self.load(&channel.id);
            let mut changed = false;
            for post in catalog
                .posts
                .iter()
                .filter(|post| post.channel_id == channel.id)
            {
                let Some(record) = manifest.posts.get_mut(&post.id) else {
                    continue;
                };
                for file in record.files.iter_mut() {
                    checked += 1;
                    progress(checked, total, &file.path);
                    let path = PathBuf::from(&file.path);
                    let metadata = match fs::metadata(&path) {
                        Ok(metadata) => metadata,
                        Err(_) => {
                            if file.present {
                                file.present = false;
                                changed = true;
                            }
                            report.missing += 1;
                            report.issues.push(VerifyIssue {
                                post_id: post.id.clone(),
                                title: post.title.clone(),
                                path: file.path.clone(),
                                kind: file.kind.clone(),
                                problem: "File is missing".to_owned(),
                            });
                            continue;
                        }
                    };
                    if !file.present {
                        file.present = true;
                        changed = true;
                    }
                    let size = metadata.len();
                    if size != file.size {
                        let previous_size = file.size;
                        file.size = size;
                        changed = true;
                        report.size_changed += 1;
                        report.issues.push(VerifyIssue {
                            post_id: post.id.clone(),
                            title: post.title.clone(),
                            path: file.path.clone(),
                            kind: file.kind.clone(),
                            problem: format!("Size changed from {previous_size} to {size} bytes"),
                        });
                    }
                    match sha256_file(&path) {
                        Ok(hash) => match &file.hash {
                            Some(previous) if previous != &hash => {
                                report.hash_mismatch += 1;
                                report.issues.push(VerifyIssue {
                                    post_id: post.id.clone(),
                                    title: post.title.clone(),
                                    path: file.path.clone(),
                                    kind: file.kind.clone(),
                                    problem: "SHA-256 does not match the manifest".to_owned(),
                                });
                            }
                            Some(_) => report.ok += 1,
                            None => {
                                report.ok += 1;
                                file.hash = Some(hash);
                            }
                        },
                        Err(error) => {
                            report.issues.push(VerifyIssue {
                                post_id: post.id.clone(),
                                title: post.title.clone(),
                                path: file.path.clone(),
                                kind: file.kind.clone(),
                                problem: error,
                            });
                        }
                    }
                    file.verified_at = Some(now());
                    record.verified_at = Some(now());
                }
            }
            if changed {
                manifest.updated_at = now();
                self.save_manifest(&channel.id, &manifest);
            }
        }

        report.checked = checked;
        report.finished_at = now();
        report
    }

    pub fn deep_verify(
        &mut self,
        data_dir: &Path,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> VerifyReport {
        let started_at = now();
        let mut report = VerifyReport {
            started_at,
            ..Default::default()
        };
        let mut expected: HashMap<String, (PathBuf, Vec<(String, String, f64)>)> = HashMap::new();
        let Ok(entries) = fs::read_dir(data_dir) else {
            report.finished_at = now();
            return report;
        };
        for entry in entries.flatten() {
            let channel_path = entry.path();
            if !channel_path.is_dir() || !has_page_files(&channel_path) {
                continue;
            }
            let Some(channel_id) = channel_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
            else {
                continue;
            };
            let posts = expected
                .entry(channel_id)
                .or_insert_with(|| (channel_path.clone(), Vec::new()));
            for (post_id, title, duration) in page_video_posts(&channel_path) {
                posts.1.push((post_id, title, duration));
            }
        }
        let total = expected
            .values()
            .map(|(_, posts)| posts.len())
            .sum::<usize>();
        let mut checked = 0;
        for (channel_id, (channel_path, posts)) in expected {
            let mut manifest = self.load(&channel_id);
            let mut changed = false;
            for (post_id, title, duration) in posts {
                checked += 1;
                progress(checked, total, &post_id);
                let archived = channel_path.join(format!("{post_id}_post_video.mp4"));
                let archived_mkv = channel_path.join(format!("{post_id}_post_video.mkv"));
                let stream = channel_path.join(format!("{post_id}_post_video.m3u8"));
                if !archived.is_file() && !archived_mkv.is_file() && !stream.is_file() {
                    report.missing += 1;
                    report.issues.push(VerifyIssue {
                        post_id: post_id.clone(),
                        title: title.clone(),
                        path: archived.to_string_lossy().into_owned(),
                        kind: "video".to_owned(),
                        problem: "Raw Patreon JSON expects a video, but neither the archived MP4 nor the source stream exists".to_owned(),
                    });
                    continue;
                }
                report.ok += 1;
                if let Some(record) = manifest.posts.get_mut(&post_id) {
                    if record.expected_duration > 0.0
                        && (record.expected_duration - duration).abs() > 0.5
                    {
                        report.source_mismatch += 1;
                        report.issues.push(VerifyIssue {
                            post_id: post_id.clone(),
                            title: title.clone(),
                            path: archived.to_string_lossy().into_owned(),
                            kind: "video".to_owned(),
                            problem: format!(
                                "Manifest duration {:.1}s does not match raw JSON duration {:.1}s",
                                record.expected_duration, duration
                            ),
                        });
                    } else if record.expected_duration == 0.0 {
                        record.expected_duration = duration;
                        changed = true;
                    }
                    if record.human_reason.is_empty() {
                        record.human_reason = unrecorded_reason();
                        changed = true;
                    }
                }
            }
            if changed {
                manifest.updated_at = now();
                self.save_manifest(&channel_id, &manifest);
            }
        }
        report.checked = checked;
        report.finished_at = now();
        report
    }

    fn load(&mut self, channel_id: &str) -> Manifest {
        if let Some(manifest) = self.manifests.get(channel_id) {
            return manifest.clone();
        }
        let path = self.manifest_path(channel_id);
        let manifest = fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Manifest>(&text).ok())
            .unwrap_or_else(|| Manifest {
                version: 1,
                channel_id: channel_id.to_owned(),
                updated_at: now(),
                attestation: self_attested(),
                posts: HashMap::new(),
            });
        self.manifests
            .insert(channel_id.to_owned(), manifest.clone());
        manifest
    }

    fn save_manifest(&mut self, channel_id: &str, manifest: &Manifest) {
        let mut manifest = manifest.clone();
        manifest.version = 2;
        manifest.attestation = self_attested();
        self.manifests
            .insert(channel_id.to_owned(), manifest.clone());
        let path = self.manifest_path(channel_id);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&manifest) {
            let _ = fs::write(path, text);
        }
    }

    fn manifest_path(&self, channel_id: &str) -> PathBuf {
        self.root.join(format!("{}.json", sanitize(channel_id)))
    }
}

pub fn save_last_report(report: &VerifyReport) {
    let path = last_report_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(report) {
        let _ = fs::write(path, text);
    }
}

pub fn load_last_report() -> Option<VerifyReport> {
    let text = fs::read_to_string(last_report_path()).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn start_verify(store: ManifestStore, catalog: Catalog) -> Receiver<VerifyEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut store = store;
        let report = {
            let mut on_progress = |checked: usize, total: usize, path: &str| {
                let _ = sender.send(VerifyEvent::Progress {
                    checked,
                    total,
                    path: path.to_owned(),
                });
            };
            store.verify(&catalog, &mut on_progress)
        };
        save_last_report(&report);
        let _ = sender.send(VerifyEvent::Done { report, store });
    });
    receiver
}

pub fn start_deep_verify(store: ManifestStore, data_dir: PathBuf) -> Receiver<VerifyEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut store = store;
        let report = {
            let mut on_progress = |checked: usize, total: usize, path: &str| {
                let _ = sender.send(VerifyEvent::Progress {
                    checked,
                    total,
                    path: path.to_owned(),
                });
            };
            store.deep_verify(&data_dir, &mut on_progress)
        };
        save_last_report(&report);
        let _ = sender.send(VerifyEvent::Done { report, store });
    });
    receiver
}

pub fn now_epoch() -> u64 {
    now()
}

fn has_page_files(path: &Path) -> bool {
    fs::read_dir(path)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            name.starts_with("page_") && name.ends_with(".json")
        })
}

fn page_video_posts(channel_path: &Path) -> Vec<(String, String, f64)> {
    let mut posts: HashMap<String, (String, f64)> = HashMap::new();
    let Ok(entries) = fs::read_dir(channel_path) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        if !entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with("page_") || !name.ends_with(".json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let Ok(page) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(items) = page.get("data").and_then(Value::as_array) else {
            continue;
        };
        for post in items {
            let id = post.get("id").and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_u64().map(|number| number.to_string()))
            });
            let Some(id) = id else {
                continue;
            };
            let attrs = post.get("attributes").unwrap_or(&Value::Null);
            let title = attrs
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let post_file = attrs.get("post_file");
            let duration = post_file
                .and_then(|file| file.get("duration"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let url = post_file
                .and_then(|file| file.get("url"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if duration > 0.0 && url.ends_with(".m3u8") {
                posts.insert(id, (title, duration));
            }
        }
    }
    posts
        .into_iter()
        .map(|(id, (title, duration))| (id, title, duration))
        .collect()
}

fn post_sources(post: &Post) -> Vec<(&'static str, PathBuf)> {
    let mut sources = Vec::new();
    if let Some(path) = &post.video_path {
        sources.push(("video", path.clone()));
    }
    for (kind, source) in [
        ("poster", post.poster.as_ref()),
        ("gallery", post.gallery.as_ref()),
        ("image", post.image.as_ref()),
        ("thumb", post.thumb.as_ref()),
    ] {
        if let Some(ImageSource::Local(path)) = source {
            sources.push((kind, path.clone()));
        }
    }
    sources
}

fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn modified(path: &Path) -> Option<u64> {
    fs::metadata(path).ok()?.modified().ok().and_then(to_unix)
}

fn to_unix(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

fn now() -> u64 {
    to_unix(SystemTime::now()).unwrap_or(0)
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut output = String::with_capacity(digest.len() * 2);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(output)
}

fn last_report_path() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        PathBuf::from(app_data)
            .join("SeshatArchive")
            .join("last-verify.json")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("last-verify.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_verify_reads_raw_json_and_finds_the_expected_video() {
        let root = std::env::temp_dir().join(format!("seshat-deep-verify-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let data = root.join("data");
        let channel = data.join("channel");
        fs::create_dir_all(&channel).unwrap();
        let page = serde_json::json!({
            "data": [
                {
                    "id": "123",
                    "attributes": {
                        "title": "A video",
                        "post_file": {
                            "url": "https://example.test/stream.m3u8",
                            "duration": 12.5
                        }
                    }
                },
                {
                    "id": "124",
                    "attributes": {
                        "title": "A text post",
                        "post_file": { "duration": 0.0 }
                    }
                }
            ]
        });
        fs::write(channel.join("page_1.json"), page.to_string()).unwrap();
        fs::write(channel.join("123_post_video.mp4"), b"media").unwrap();

        let mut store = ManifestStore::with_root(root.join("manifests"));
        let mut progress = |_checked: usize, _total: usize, _path: &str| {};
        let report = store.deep_verify(&data, &mut progress);
        assert_eq!(report.checked, 1);
        assert_eq!(report.ok, 1);
        assert_eq!(report.missing, 0);
        assert!(!report.has_issues());

        fs::remove_file(channel.join("123_post_video.mp4")).unwrap();
        let report = store.deep_verify(&data, &mut progress);
        assert_eq!(report.missing, 1);
        assert!(report.has_issues());
        let _ = fs::remove_dir_all(&root);
    }
}
